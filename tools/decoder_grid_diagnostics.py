"""Compare two existing FFmpeg RGB64 streams against integer showinfo PTS.

A first-frame-per-bucket comparison is a diagnostic only: a reset can also
lose an earlier frame. Never repair or overwrite the input files.
"""
import argparse
from collections import Counter
from fractions import Fraction
import json
from pathlib import Path
import re

GRID_BYTES = 64 * 64 * 3
MAX_BYTES = 128 * 1024 * 1024
CONFIG = re.compile(r"config in time_base:\s*(\d+)/(\d+)")
FRAME = re.compile(r"\bn:\s*(\d+)\s+pts:\s*(-?\d+)\s+pts_time:")


def read_stream(raw, log):
    if raw.stat().st_size > MAX_BYTES or log.stat().st_size > MAX_BYTES:
        raise ValueError("diagnostic input exceeds size limit")
    data = log.read_bytes()
    text = data.decode("utf-16" if data.startswith((b"\xff\xfe", b"\xfe\xff"))
                       else "utf-8-sig", errors="replace")
    time_base = None
    previous = None
    resets = []
    records = []
    with raw.open("rb") as grids:
        for line in text.splitlines():
            if "showinfo" not in line:
                continue
            config = CONFIG.search(line)
            if config:
                time_base = Fraction(*map(int, config.groups()))
                if time_base <= 0:
                    raise ValueError("invalid filter timebase")
            match = FRAME.search(line)
            if not match:
                continue
            if time_base is None:
                raise ValueError("missing filter timebase")
            index, pts = map(int, match.groups())
            time = pts * time_base
            if previous is not None and index == 0:
                resets.append(float(time))
            elif index != (0 if previous is None else previous + 1):
                raise ValueError("non-consecutive showinfo counter")
            previous = index
            frame = grids.read(GRID_BYTES)
            if len(frame) != GRID_BYTES:
                raise ValueError("short RGB stream")
            records.append((time, frame))
        if grids.read(1) or not records:
            raise ValueError("RGB/PTS count mismatch or empty stream")
    return records, resets


def compare(reference, candidate, hz):
    def first_by_bucket(rows):
        result = {}
        for time, frame in rows:
            bucket = time * hz // 1
            result.setdefault(bucket, (time, frame))
        return list(result.values())

    def groups(rows):
        result = {}
        for time, frame in rows:
            result.setdefault(time, []).append(frame)
        return result

    left, right = groups(reference), groups(candidate)
    missing = left.keys() - right.keys()
    extra = right.keys() - left.keys()
    common = left.keys() & right.keys()
    wrong = {time for time in common
             if not all(frame in right[time] for frame in left[time])}
    dedup = first_by_bucket(candidate)
    buckets = Counter(time * hz // 1 for time, _ in candidate)
    return dict(
        reference_samples=len(reference), candidate_samples=len(candidate),
        reference_nonmonotonic_steps=sum(b[0] <= a[0] for a, b in zip(reference, reference[1:])),
        candidate_nonmonotonic_steps=sum(b[0] <= a[0] for a, b in zip(candidate, candidate[1:])),
        reference_duplicate_timestamps=len(reference) - len(left),
        candidate_duplicate_timestamps=len(candidate) - len(right),
        missing_reference_timestamps=len(missing), extra_candidate_timestamps=len(extra),
        common_timestamps=len(common), common_timestamps_without_exact_rgb=len(wrong),
        first_missing_times=[float(t) for t in sorted(missing)[:10]],
        first_extra_times=[float(t) for t in sorted(extra)[:10]],
        first_changed_times=[float(t) for t in sorted(wrong)[:10]],
        duplicate_candidate_buckets=[dict(bucket=int(k), count=n)
                                     for k, n in sorted(buckets.items()) if n > 1][:20],
        first_per_bucket_samples=len(dedup),
        first_per_bucket_exact_pts_and_rgb=dedup == reference,
        first_per_bucket_exact_pts=[t for t, _ in dedup] == [t for t, _ in reference],
        first_per_bucket_exact_rgb=[f for _, f in dedup] == [f for _, f in reference],
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, required=True)
    parser.add_argument("--hz", type=int, choices=(4, 8), default=8)
    args = parser.parse_args()
    try:
        left, left_resets = read_stream(args.directory / "software.rgb",
                                        args.directory / "software.log")
        right, right_resets = read_stream(args.directory / "cuda.rgb",
                                          args.directory / "cuda.log")
        result = compare(left, right, args.hz)
        result.update(software_graph_resets=left_resets, cuda_graph_resets=right_resets)
    except (OSError, ValueError, ZeroDivisionError) as error:
        parser.exit(1, f"Could not compare raw grids ({type(error).__name__}). Check logs and raw files.\n")
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
