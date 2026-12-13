"""Measure shortlist and strict native recall for encoded transformed excerpts."""

import argparse
import csv
import os
from pathlib import Path
import random
import re
import subprocess
import sys
import tempfile
import time

from spatial_cache_bench import texture


def encode(path, frames, filters=None, quality=None):
    command = [
        "ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format",
        "gray", "-video_size", "128x128", "-framerate", "4", "-i", "pipe:0",
        "-threads", "1", "-filter_threads", "1",
    ]
    if filters:
        command.extend(["-vf", filters])
    if quality is None:
        command.extend(["-c:v", "ffv1"])
    else:
        command.extend(["-c:v", "mpeg4", "-q:v", str(quality), "-pix_fmt", "yuv420p"])
    subprocess.run(command + [str(path)], input=b"".join(frames),
                   check=True, timeout=30)


def bordered(frame, border):
    pixels = bytearray(border)
    for y in range(24, 104):
        row = slice(y * 128 + 24, y * 128 + 104)
        pixels[row] = frame[row]
    return bytes(pixels)


def trial(example, root, seed, name, query, target, filters, quality, positive,
          query_filters=None):
    case = root / name
    case.mkdir()
    source = case / "query.mkv"
    destination = case / "target.mkv"
    encode(source, query, query_filters)
    encode(destination, target, filters, quality)
    command = [str(example.resolve()), str(case / "cache"), "64", "16",
               str(source), "0", "20", str(destination), "0", "32"]
    started = time.monotonic()
    run = subprocess.run(command, check=True, stdout=subprocess.PIPE,
                         text=True, timeout=120)
    wall = time.monotonic() - started
    lines = run.stdout.splitlines()
    counters = dict(field.split("=", 1) for field in lines[0].split())
    rows = [line for line in lines if line.startswith("file=1 ")]
    candidates = [float(re.search(r"target_s=([0-9.]+)", line)[1]) for line in rows]
    accepted = [line for line in rows if " Verified " in line]
    offsets = [float(re.search(r"\boffset_s=(-?[0-9.]+)", line)[1]) for line in accepted]
    models = [re.search(r"model=Similarity \{([^}]+)\}", line)[1] for line in accepted]
    expected_rows = [line for value, line in zip(candidates, rows)
                     if abs(value - 2.0) <= 0.125]
    shortlisted = bool(expected_rows)
    expected_verdict = ";".join(re.search(r" (Verified|Rejected|Unaligned) ", line)[1]
                                for line in expected_rows)
    def total_counter(name):
        return sum(int(match[1]) for line in rows
                   if (match := re.search(rf"\b{name}=(\d+)", line)))
    verified = any(abs(value - 2.0) <= 0.125 for value in offsets)
    if not positive and accepted:
        raise RuntimeError(f"false acceptance {seed}/{name}: {accepted}")
    if positive and any(abs(value - 2.0) > 0.125 for value in offsets):
        raise RuntimeError(f"incorrect native offset {seed}/{name}: {accepted}")
    if name in ("identity", "rotate_resize") and not (shortlisted and verified):
        raise RuntimeError(f"required positive regression {seed}/{name}: {run.stdout}")
    return {
        "seed": seed, "case": name, "positive": int(positive),
        "dense": int(os.environ.get("UNCOPY_SPATIAL_DENSE") == "1"),
        "pool": int(os.environ.get("UNCOPY_SPATIAL_POOL") == "1"),
        "sequence": int(os.environ.get("UNCOPY_SPATIAL_SEQUENCE") == "1"),
        "candidates": len(candidates), "expected_start_retained": int(shortlisted and positive),
        "expected_native_verified": int(verified and positive),
        "accepted_windows": len(accepted),
        "offsets": ";".join(f"{value:.6f}" for value in offsets),
        "models": ";".join(models),
        "candidate_starts": ";".join(f"{value:.6f}" for value in candidates),
        "accepted_starts": ";".join(re.search(r"target_s=([0-9.]+)", line)[1]
                                    for line in accepted),
        "expected_verdict": expected_verdict if positive else "",
        "dense_models": total_counter("dense_models"),
        "pooled_models": total_counter("pooled_models"),
        "preparation_s": counters["preparation_s"],
        "retrieval_s": counters["retrieval_s"],
        "wall_s": f"{wall:.6f}",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("example", type=Path)
    args = parser.parse_args()
    writer = None
    for seed in (42, 173):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            rng = random.Random(seed)
            query = [texture(rng) for _ in range(20)]
            background = [texture(rng) for _ in range(32)]
            planted = background.copy()
            planted[8:28] = query
            anchors = background.copy()
            for i in (0, 10, 19):
                anchors[8 + i] = query[i]
            border = texture(rng)
            shared_query = [bordered(frame, border) for frame in query]
            shared_target = [bordered(frame, border) for frame in background]
            reversed_excerpt = background.copy()
            reversed_excerpt[8:28] = query[::-1]
            cases = [
                ("identity", query, planted, None, None, True),
                ("rotate_resize", query, planted, "transpose=clock,scale=96:96", 3, True),
                ("crop_rotate", query, planted, "crop=96:96,transpose=clock", 6, True),
                ("combined_heavy", query, planted,
                 "crop=96:96,rotate=15*PI/180,scale=96:96,eq=brightness=0.04", 12, True),
                ("anchor_decoy", query, anchors, None, 3, False),
                ("shared_border", shared_query, shared_target, None, 3, False),
                ("rotate_180", query, planted, "hflip,vflip", 6, True),
                ("portrait_in_landscape", query, planted,
                 "crop=80:128,transpose=clock,pad=160:96:16:8:color=black", 6,
                 True, "crop=80:128"),
                ("offcenter_crop", query, planted, "crop=96:96:8:24", 6, True),
                ("reverse_time", query, reversed_excerpt, None, 3, False),
            ]
            for name, source, target, filters, quality, positive, *query_filters in cases:
                row = trial(args.example, root, seed, name, source, target,
                            filters, quality, positive, *query_filters)
                if writer is None:
                    writer = csv.DictWriter(sys.stdout, fieldnames=list(row))
                    writer.writeheader()
                writer.writerow(row)
                sys.stdout.flush()


if __name__ == "__main__":
    main()
