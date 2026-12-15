"""Generated-only progressive discovery lab. Missing proposals are UNKNOWN.

Compare actual codec discard modes, not merely a lower output sampling rate.
The simple RGB anchor score is a research proposal, never Uncopy evidence.
"""
import argparse
from collections import defaultdict
import hashlib
import json
import math
from pathlib import Path
import re
import tempfile
import time

from decoder_benchmark import tool_version
from decoder_fixtures import encode
from decoder_research import GRID, RGB, SELECT, scenes, timed

HZ = 8
DURATION = 36
SIDE = 8
FEATURE_BYTES = SIDE * SIDE * 3
MAX_CANDIDATES = 4
ANCHOR_ERROR = 16
VERIFY_FRACTION = 0.8


def read_grids(path, discard=None, window=None):
    """Bounded generated CFR fixture; preserve actual sample bucket identity."""
    command = ["ffmpeg", "-nostdin", "-hide_banner", "-nostats", "-v", "info",
               "-xerror", "-filter_threads", "1", "-threads", "1"]
    if discard:
        command += ["-skip_frame", discard]
    chain = []
    count = None
    if window is not None:
        start, end = window
        if not 0 <= start < end <= DURATION * HZ:
            raise ValueError("invalid verification window")
        command += ["-copyts", "-ss", str(start / HZ)]
        chain.append(f"trim=start={start / HZ}:end={end / HZ}")
        count = end - start
    else:
        chain.append("setpts=PTS-STARTPTS")
    chain.extend([SELECT, RGB, "showinfo=checksum=0"])
    command += ["-protocol_whitelist", "file", "-i", path, "-map", "0:V:0",
                "-an", "-sn", "-dn", "-vf", ",".join(chain),
                "-fps_mode", "passthrough", "-threads", "1"]
    # Stop at the expected selected output count. Unlike trim alone, this
    # does not deliberately decode the rest of the generated source.
    if count is not None:
        command += ["-frames:v", count]
    result, elapsed = timed(command + ["-f", "rawvideo", "pipe:1"])
    times = [float(t) for t in re.findall(
        rb"showinfo[^\n]*\bn:\s*\d+[^\n]*?pts_time:\s*(\S+)", result.stderr)]
    if not times or len(times) * GRID != len(result.stdout) or len(times) > DURATION * HZ:
        raise ValueError("incomplete or oversized generated grid sequence")
    if not all(math.isfinite(t) and 0 <= t < DURATION for t in times):
        raise ValueError("invalid generated timestamp")
    # Discarded B frames may move the actual selected frame inside a
    # bucket. Retain the time separately; bucket identity is not parity.
    ticks = [math.floor(t * HZ + 0.0001) for t in times]
    if any(b <= a for a, b in zip(ticks, ticks[1:])):
        raise ValueError("non-monotone generated sample buckets")
    return [(tick, (t, result.stdout[i * GRID:(i + 1) * GRID]))
            for i, (tick, t) in enumerate(zip(ticks, times))], elapsed


def grid_identity(sample):
    timestamp, grid = sample
    return timestamp, hashlib.sha256(grid).digest()


def exact_range(grids, start, end):
    return ([tick for tick, _ in grids] == list(range(start, end))
            and all(timestamp == tick / HZ for tick, (timestamp, _) in grids))


def feature(grid):
    """8x8 RGB block averages of the reference 64x64 grid."""
    if len(grid) != GRID:
        raise ValueError("invalid grid")
    values = []
    for y in range(SIDE):
        for x in range(SIDE):
            for channel in range(3):
                total = sum(sum(grid[(row * 64 + x * 8) * 3 + channel:
                                     (row * 64 + x * 8 + 8) * 3 + channel:3])
                            for row in range(y * 8, y * 8 + 8))
                values.append(total // 64)
    return bytes(values)


def rotate(value):
    if len(value) != FEATURE_BYTES:
        raise ValueError("invalid feature")
    return b"".join(value[((SIDE - 1 - x) * SIDE + y) * 3:
                          ((SIDE - 1 - x) * SIDE + y) * 3 + 3]
                    for y in range(SIDE) for x in range(SIDE))


def orientations(value):
    values = [value]
    for _ in range(3):
        values.append(rotate(values[-1]))
    return values


def error(left, right):
    return sum(abs(a - b) for a, b in zip(left, right)) / FEATURE_BYTES


def describe(grids):
    return [(tick, feature(grid)) for tick, (_, grid) in grids]


def propose(source, query, source_count, limit=MAX_CANDIDATES, *, allowed_offsets=None):
    """Bounded offset/rotation proposals; one vote per observed query bucket."""
    if not query or not 1 <= limit <= MAX_CANDIDATES:
        return []
    votes = defaultdict(list)
    query_length = query[-1][0] + 1
    oriented = [(t, orientations(value)) for t, value in query]
    for t, left in source:
        for q, choices in oriented:
            offset = t - q
            if offset < 0 or offset + query_length > source_count:
                continue
            if allowed_offsets is not None and offset not in allowed_offsets:
                continue
            for rotation, right in enumerate(choices):
                distance = error(left, right)
                if distance <= ANCHOR_ERROR:
                    votes[offset, rotation].append(distance)
    ranked = sorted(votes.items(), key=lambda item: (-len(item[1]),
                    sum(item[1]) / len(item[1]), item[0]))
    return [dict(offset=offset, rotation=rotation, votes=len(distances),
                 mean_anchor_error=sum(distances) / len(distances))
            for (offset, rotation), distances in ranked[:limit]]


def verify(source, query, candidate):
    offset, rotation = candidate["offset"], candidate["rotation"]
    samples = dict(source)
    if not query:
        return False
    matched = sum(t + offset in samples and
                  error(samples[t + offset], orientations(value)[rotation]) <= ANCHOR_ERROR
                  for t, value in query)
    return matched / len(query) >= VERIFY_FRACTION


def largest_gap(grids, count):
    ticks = [-1, *(tick for tick, _ in grids), count]
    return max(b - a - 1 for a, b in zip(ticks, ticks[1:]))


def fixtures(root, gop, size):
    source = scenes(root / "source.mp4", 314, DURATION, gop, size)
    positives = [
        ("plain", 9, 42, "scale=320:240"),
        ("rotated", 91, 42, "transpose=clock,scale=240:320"),
        ("between", 144, 40, "scale=320:240"),
        ("cropped", 144, 40, "crop=iw*0.9:ih*0.9,scale=320:240"),
    ]
    queries = []
    for name, start, count, filter_graph in positives:
        path = encode(root / (name + ".mp4"), "-ss", start / HZ, "-i", source,
                      "-t", count / HZ, "-vf", filter_graph, "-c:v", "libx264",
                      "-pix_fmt", "yuv420p", "-threads", 2, "-preset", "fast")
        queries.append((name, path, start, count))
    other = scenes(root / "unrelated.mp4", 715, 6, 48, size)
    static = encode(root / "static.mp4", "-f", "lavfi", "-i",
                    "color=black:s=320x240:r=24:d=6", "-c:v", "libx264", "-threads", 2)
    return source, queries + [("unrelated", other, None, 48), ("static", static, None, 48)]


def experiment(root, gop, size):
    source, queries = fixtures(root, gop, size)
    count = DURATION * HZ
    dense, dense_seconds = read_grids(source)
    if not exact_range(dense, 0, count):
        raise ValueError("dense reference missing samples")
    dense_hash = {t: grid_identity(sample) for t, sample in dense}
    query_features = {}
    query_seconds = 0
    for name, path, expected, length in queries:
        grids, elapsed = read_grids(path)
        if not exact_range(grids, 0, length):
            raise ValueError("dense query missing samples")
        started = time.perf_counter()
        query_features[name] = describe(grids)
        query_seconds += elapsed + time.perf_counter() - started
    profiles = []
    for profile, discard in (("dense", None), ("nonreference-discard", "noref"),
                             ("keyframes", "nokey")):
        grids, elapsed = (dense, dense_seconds) if discard is None else read_grids(source, discard)
        started = time.perf_counter()
        features = describe(grids)
        feature_seconds = time.perf_counter() - started
        source_ticks = {t for t, _ in grids}
        exact_count = sum(dense_hash.get(t) == grid_identity(sample) for t, sample in grids)
        exact_samples = exact_count == len(grids)
        rows = []
        proposal_seconds = verification_seconds = 0
        seeks = verified_samples = 0
        verification_cache = {}
        for name, _, expected, length in queries:
            query = query_features[name]
            started = time.perf_counter()
            candidates = propose(features, query, count)
            proposal_seconds += time.perf_counter() - started
            checked = []
            for candidate in candidates:
                offset = candidate["offset"]
                if discard is None:
                    window_features = features
                    exact = True
                else:
                    key = (offset, offset + length)
                    if key not in verification_cache:
                        restored, seconds = read_grids(source, window=key)
                        seeks += 1
                        verified_samples += len(restored)
                        exact = (exact_range(restored, *key)
                                 and all(dense_hash.get(t) == grid_identity(sample)
                                         for t, sample in restored))
                        started = time.perf_counter()
                        window_features = describe(restored)
                        verification_seconds += seconds + time.perf_counter() - started
                        verification_cache[key] = (window_features, exact)
                    else:
                        window_features, exact = verification_cache[key]
                started = time.perf_counter()
                matched = exact and verify(window_features, query, candidate)
                verification_seconds += time.perf_counter() - started
                checked.append(dict(**candidate, exact_window=exact, descriptor_verified=matched))
            rows.append(dict(query=name, planted_offset_ticks=expected,
                             anchors_inside=None if expected is None else
                             sum(expected <= t < expected + length for t in source_ticks),
                             proposed=any(c["offset"] == expected for c in checked),
                             proposed_with_two_votes=any(c["offset"] == expected and c["votes"] >= 2
                                                         for c in checked),
                             localized=any(c["offset"] == expected and c["descriptor_verified"]
                                           for c in checked),
                             wrong_verified=sum(c["descriptor_verified"] and c["offset"] != expected
                                                for c in checked),
                             candidates=checked))
        profiles.append(dict(profile=profile, source_samples=len(grids),
                             source_decode_seconds=elapsed, source_feature_seconds=feature_seconds,
                             largest_unobserved_gap_ticks=largest_gap(grids, count),
                             sampled_grids_equal=exact_samples, exact_sample_count=exact_count,
                             proposal_seconds=proposal_seconds,
                             verification_seconds=verification_seconds, seek_processes=seeks,
                             verified_samples=verified_samples,
                             observed_total_seconds=elapsed + feature_seconds + query_seconds
                             + proposal_seconds + verification_seconds,
                             planted_localized=sum(r["localized"] for r in rows),
                             wrong_verified=sum(r["wrong_verified"] for r in rows),
                             queries=rows))
    # A missing sparse proposal is an observation, not a failed gate. Require
    # the dense plain/rotation controls and exact bounded replay, not sparse
    # recall; this lab exists to reveal coverage gaps.
    valid = (all(r["localized"] for r in profiles[0]["queries"][:3])
             and not any(r["wrong_verified"] for r in profiles[0]["queries"][-2:])
             and all(c["exact_window"] for p in profiles for r in p["queries"]
                     for c in r["candidates"]))
    return dict(gop=gop, size=size, valid=valid, query_seconds=query_seconds, profiles=profiles)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--gop", nargs="+", type=int, default=[24, 192, 384],
                        choices=(24, 96, 192, 384))
    parser.add_argument("--size", choices=("640:360", "1280:720"), default="640:360")
    args = parser.parse_args(argv)
    if args.output.exists() or len(set(args.gop)) != len(args.gop):
        parser.error("output already exists or duplicate GOP settings")
    runs = []
    for gop in args.gop:
        with tempfile.TemporaryDirectory(prefix="uncopy-progressive-") as work:
            runs.append(experiment(Path(work), gop, args.size))
    result = dict(schema_version=1, generated_only=True, research_only=True,
                  ffmpeg=tool_version("ffmpeg"), ffprobe=tool_version("ffprobe"),
                  valid=all(row["valid"] for row in runs), runs=runs,
                  note="Missing proposals are unknown. Descriptor verification is not product evidence. "
                       "Sample output counts are not all codec work. Timings are fixture observations.")
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(result, file, indent=2, allow_nan=False)
        file.write("\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(not result["valid"])


if __name__ == "__main__":
    raise SystemExit(main())
