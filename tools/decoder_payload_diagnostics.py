"""Diagnose stored beta.4 RGB16 fingerprint drift without decoding media.

Only use complete local benchmark reports/caches. Payload hashes are checked
against the original benchmark summary; this is a diagnostic reader, not
an alternative to the Rust cache reader's BLAKE3 integrity validation.
Pair by exact stored duration and sampling rate only when unique.
"""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import struct
from statistics import median

FRAME_BYTES = 16 * 16 * 3
RECORD_BYTES = 8 + FRAME_BYTES
MAX_ENTRY_BYTES = 64 * 1024 * 1024


def read_entry(path):
    if not 97 <= path.stat().st_size <= MAX_ENTRY_BYTES:
        raise ValueError("unexpected fingerprint entry size")
    data = path.read_bytes()
    if data[:8] != b"UNCPFP01":
        raise ValueError("unexpected fingerprint magic")
    hz, duration, count = struct.unpack_from("<IdB", data, 40)
    if hz not in (4, 8) or not math.isfinite(duration) or duration <= 0 or count not in (1, 2):
        raise ValueError("unexpected fingerprint header")
    offset = 53
    end = len(data) - 32
    variants = []
    for _ in range(count):
        if offset + 12 > end:
            raise ValueError("truncated variant")
        x, y, w, h, samples = struct.unpack_from("<4BQ", data, offset)
        offset += 12
        if not (w and h and x + w <= 64 and y + h <= 64 and samples
                and offset + samples * RECORD_BYTES <= end):
            raise ValueError("invalid region or record count")
        frames = {}
        last = -1.0
        for _ in range(samples):
            time, = struct.unpack_from("<d", data, offset)
            if not math.isfinite(time) or time < 0 or time <= last:
                raise ValueError("invalid timestamp order")
            frames[time] = data[offset + 8:offset + RECORD_BYTES]
            last = time
            offset += RECORD_BYTES
        variants.append(((x, y, w, h), frames))
    if offset != end:
        raise ValueError("unexpected trailing data")
    return (hz, duration), hashlib.sha256(data[40:end]).hexdigest(), variants


def read_cache(root, row):
    cache = (root / row["report"]).parent / "cache"
    entries = [read_entry(path) for path in sorted(cache.glob("*.ucfp"))]
    if Counter(entry[1] for entry in entries) != Counter(row["fingerprint_payload_sha256"]):
        raise ValueError("cache payloads differ from original summary")
    grouped = defaultdict(list)
    for key, digest, variants in entries:
        grouped[key].append((digest, variants))
    return grouped


def sequence_diagnostics(left, right):
    """Report order alignment and unique exact RGB anchors, not identity proof."""
    def delta_stats(deltas):
        return dict(count=len(deltas), minimum=min(deltas, default=None),
                    median=median(deltas) if deltas else None,
                    maximum=max(deltas, default=None))

    a, b = list(left), list(right)
    shifts = []
    for shift in range(-2, 3):
        pairs = [(t, b[i + shift]) for i, t in enumerate(a)
                 if 0 <= i + shift < len(b)]
        if pairs:
            exact = [(t, u) for t, u in pairs if left[t] == right[u]]
            shifts.append(dict(candidate_index_minus_reference=shift,
                               paired_samples=len(pairs), exact_rgb=len(exact),
                               timestamp_delta_seconds=delta_stats([u - t for t, u in pairs])))
    # Ambiguous repeating/static RGB fingerprints are not unique anchors.
    def unique(frames):
        counts = Counter(frames.values())
        return {frame: t for t, frame in frames.items() if counts[frame] == 1}

    l, r = unique(left), unique(right)
    common = l.keys() & r.keys()
    return dict(reference_first_times=a[:12], candidate_first_times=b[:12],
                reference_last_times=a[-4:], candidate_last_times=b[-4:],
                index_alignment=shifts,
                unique_exact_rgb_timestamp_delta_seconds=delta_stats(
                    [r[frame] - l[frame] for frame in common]))


def compare_variants(reference, candidate):
    output = []
    for (region, left), (other_region, right) in zip(reference, candidate):
        common = left.keys() & right.keys()
        changed = sorted(t for t in common if left[t] != right[t])
        total_error = maximum_error = 0
        for t in changed:
            errors = [abs(a - b) for a, b in zip(left[t], right[t])]
            total_error += sum(errors)
            maximum_error = max(maximum_error, max(errors))
        output.append(dict(region_equal=region == other_region,
                           reference_samples=len(left), candidate_samples=len(right),
                           sequence=sequence_diagnostics(left, right),
                           missing_timestamps=len(left.keys() - right.keys()),
                           extra_timestamps=len(right.keys() - left.keys()),
                           changed_common_frames=len(changed),
                           first_changed_time=changed[0] if changed else None,
                           maximum_channel_difference=maximum_error,
                           mean_absolute_difference_on_common_frames=(
                               total_error / (len(common) * FRAME_BYTES) if common else None)))
    return output


def diagnose(summary, candidate, trial):
    data = json.loads(summary.read_text(encoding="utf-8-sig"))
    def select(profile):
        rows = [r for r in data["runs"] if r["profile"] == profile
                and r["trial"] == trial and r["phase"] == "cold"
                and r.get("build_role", "candidate") == "candidate"]
        if len(rows) != 1:
            raise ValueError("expected exactly one cold row per profile and trial")
        return rows[0]

    base, test = select("software"), select(candidate)
    if base["problems"] or base["exit_code"] or base["jobs"] != test["jobs"]:
        raise ValueError("reference not complete or worker count differs")
    left = read_cache(summary.parent, base)
    right = read_cache(summary.parent, test)
    output = []
    for key in sorted(left.keys() | right.keys()):
        l, r = left.get(key, []), right.get(key, [])
        row = dict(sampling_hz=key[0], duration_seconds=key[1],
                   reference_entries=len(l), candidate_entries=len(r))
        if len(l) > 1 or len(r) > 1:
            row["status"] = "ambiguous_duration"
        elif not l or not r:
            row["status"] = "missing_candidate" if l else "unexpected_candidate"
        elif l[0][0] == r[0][0]:
            row["status"] = "exact_payload"
        else:
            row.update(status="different_payload",
                       reference_variants=len(l[0][1]), candidate_variants=len(r[0][1]),
                       variants=compare_variants(l[0][1], r[0][1]))
        output.append(row)
    return dict(trial=trial, candidate=candidate, candidate_issues=test["issues"],
                rows=output,
                note="Duration pairing is diagnostic, not content identity proof. No source paths or hashes included.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--summary", required=True, type=Path)
    parser.add_argument("--candidate", default="cuda-planar-stream")
    parser.add_argument("--trial", type=int, default=1)
    args = parser.parse_args()
    try:
        result = diagnose(args.summary, args.candidate, args.trial)
    except (OSError, ValueError, KeyError, struct.error) as error:
        # Filesystem exception strings may include private paths.
        parser.exit(1, f"Diagnostic could not finish ({type(error).__name__}). Check original cache and summary.\n")
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
