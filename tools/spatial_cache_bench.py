"""Generate private temporary fixtures and stream validated cache measurements as CSV."""

import argparse
import csv
import os
from pathlib import Path
import random
import shutil
import subprocess
import tempfile
import time


def texture(rng):
    # Independent 4x4 blocks keep distributed motion at all three raster sizes.
    rows = []
    for _ in range(32):
        row = bytes(pixel for _ in range(32) for pixel in [rng.randrange(32, 208)] * 4)
        rows.append(row * 4)
    return b"".join(rows)


def encode(path, frames):
    subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format",
         "gray", "-video_size", "128x128", "-framerate", "4", "-i", "pipe:0",
         "-threads", "1", "-c:v", "ffv1", str(path)],
        input=b"".join(frames), check=True, timeout=30,
    )


def check_library(example, root, seed):
    command = [str(example.resolve()), str(root / "library-cache"), "64", "12",
               str(root / "query.mkv"), "0", "20",
               str(root / "target.mkv"), "0", "136",
               str(root / "control.mkv"), "0", "20"]
    results = []
    metrics = []
    source_bytes = sum((root / name).stat().st_size
                       for name in ("query.mkv", "target.mkv", "control.mkv"))
    for warm in (False, True):
        if warm:
            # This directory belongs exclusively to this temporary fixture.
            # A warm inventory must not need any scheduled raster entries.
            shutil.rmtree(root / "library-cache" / "spatial-scheduled-v1")
        started = time.monotonic()
        run = subprocess.run(command, check=True, stdout=subprocess.PIPE,
                             text=True, timeout=120)
        wall = time.monotonic() - started
        lines = run.stdout.splitlines()
        expected = ("sketch_hits=3 frames_decoded=0 inventory_hits=3" if warm
                    else "sketch_hits=0 frames_decoded=176 inventory_hits=0")
        if expected not in lines[0]:
            raise RuntimeError(f"unexpected library cache counters: {lines[0]}")
        counters = dict(field.split("=", 1) for field in lines[0].split())
        if (int(counters["posting_hits"]), int(counters["posting_misses"])) != (
                (1, 0) if warm else (0, 1)):
            raise RuntimeError(f"unexpected posting cache counters: {lines[0]}")
        expected_bytes = source_bytes if warm else source_bytes * 2
        if int(counters["preparation_hash_bytes"]) != expected_bytes:
            raise RuntimeError(f"unexpected source hash cost: {lines[0]}")
        cache = root / "library-cache"
        metrics.append({
            "seed": seed, "mode": "raster_cache", "warm": int(warm), **counters,
            "source_bytes": source_bytes,
            "cache_bytes": sum(p.stat().st_size for p in cache.rglob("*") if p.is_file()),
            "wall_s": f"{wall:.6f}",
        })
        verified = [line for line in lines if " Verified " in line]
        if (len(verified) != 2 or any(not line.startswith("file=1 ") for line in verified)
                or sorted(line.split()[1] for line in verified)
                != ["target_s=23.250000", "target_s=6.750000"]):
            raise RuntimeError("expected only the two brightness-adjusted occurrences")
        results.append(lines[1:-1])  # Exclude timing-bearing summaries.
    if results[0] != results[1]:
        raise RuntimeError("cold/warm library candidate or native evidence changed")
    # Change only query length; target inventories and the posting shard
    # must remain warm even though the new query window is not cached.
    shorter = command.copy()
    shorter[6] = "12"
    run = subprocess.run(shorter, check=True, stdout=subprocess.PIPE,
                         text=True, timeout=120)
    counters = dict(field.split("=", 1) for field in run.stdout.splitlines()[0].split())
    if (int(counters["inventory_hits"]), int(counters["frames_decoded"]),
            int(counters["posting_hits"]), int(counters["posting_misses"])) != (2, 12, 1, 0):
        raise RuntimeError(f"query length invalidated target caches: {counters}")
    # Move only this generated fixture's posting namespace out of the way.
    # A zero-byte cap must build in memory, preserve native evidence, and
    # leave no new posting records (the zero-length lock is not a record).
    cache = root / "library-cache"
    (cache / "spatial-postings-v1").rename(root / "saved-fixture-postings")
    env = dict(os.environ, UNCOPY_SPATIAL_POSTING_MAX_BYTES="0")
    run = subprocess.run(command, check=True, stdout=subprocess.PIPE,
                         text=True, timeout=120, env=env)
    lines = run.stdout.splitlines()
    counters = dict(field.split("=", 1) for field in lines[0].split())
    if (int(counters["posting_hits"]), int(counters["posting_misses"]),
            int(counters["posting_writes"]), int(counters["posting_skipped"])) != (0, 1, 0, 1):
        raise RuntimeError(f"zero-cap cache counters: {counters}")
    if list((cache / "spatial-postings-v1").glob("*.ucpi")):
        raise RuntimeError("zero-cap cache wrote a posting record")
    if lines[1:-1] != results[0]:
        raise RuntimeError("capacity admission changed native evidence")
    # Fresh compact-only store must produce the same result without retaining
    # any scheduled pixels. Both inventory modes share the decoder profile.
    compact = command.copy()
    compact[1] = str(root / "compact-cache")
    env = dict(os.environ, UNCOPY_SPATIAL_SKETCH_ONLY="1")
    for warm in (False, True):
        started = time.monotonic()
        run = subprocess.run(compact, check=True, stdout=subprocess.PIPE,
                             text=True, timeout=120, env=env)
        wall = time.monotonic() - started
        lines = run.stdout.splitlines()
        counters = dict(field.split("=", 1) for field in lines[0].split())
        if (int(counters["inventory_hits"]), int(counters["frames_decoded"]),
                int(counters["preparation_hash_bytes"])) != (
                    (3, 0, source_bytes) if warm else (0, 176, source_bytes * 2)):
            raise RuntimeError(f"compact-only counters: {counters}")
        cache = root / "compact-cache"
        if list(cache.rglob("*.ucsr")):
            raise RuntimeError("compact-only mode retained scheduled rasters")
        if lines[1:-1] != results[0]:
            raise RuntimeError("compact-only mode changed native evidence")
        metrics.append({
            "seed": seed, "mode": "sketch_only", "warm": int(warm), **counters,
            "source_bytes": source_bytes,
            "cache_bytes": sum(p.stat().st_size for p in cache.rglob("*") if p.is_file()),
            "wall_s": f"{wall:.6f}",
        })
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("--library-example", type=Path)
    parser.add_argument("--library-metrics", type=Path)
    args = parser.parse_args()
    if args.library_metrics and not args.library_example:
        parser.error("--library-metrics requires --library-example")
    metrics = []
    for seed in (42, 173):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            rng = random.Random(seed)
            query = [texture(rng) for _ in range(20)]
            controls = random.Random(seed + 1000)
            target = [texture(controls) for _ in range(152)]
            encode(root / "control.mkv", target[:24])
            for start in (27, 93):
                target[start:start + len(query)] = [
                    bytes(value + 12 for value in frame) for frame in query
                ]
            encode(root / "query.mkv", query)
            encode(root / "target.mkv", target)
            if args.library_example:
                metrics.extend(check_library(args.library_example, root, seed))
            subprocess.run([str(args.executable.resolve()), str(root), str(seed)],
                           check=True, timeout=300)
    if args.library_metrics:
        with args.library_metrics.open("x", encoding="utf-8", newline="") as output:
            writer = csv.DictWriter(output, fieldnames=list(metrics[0]))
            writer.writeheader()
            writer.writerows(metrics)


if __name__ == "__main__":
    main()
