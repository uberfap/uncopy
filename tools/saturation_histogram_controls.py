#!/usr/bin/env python3
"""Lossless budget-overflow oracle with cold/warm CLI and independent negatives."""
import argparse
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
import time
from decoder_benchmark import payloads
from evidence import require
from saturation_long_edit_controls import check, scan
from saturation_replay_controls import encode, frames, rotate_clockwise

STRIDE = 64 * 64 * 3


def fixture(root, hz):
    root.mkdir()
    count, segment, gap = (4160, 80, 64) if hz == 8 else (6250, 104, 80)
    source = b"".join(frames(73, count))
    first = rotate_clockwise(source[930 * STRIDE:(930 + segment) * STRIDE])
    second = source[32 * STRIDE:(32 + segment) * STRIDE]
    query_count = 2 * segment + gap
    target = root / "a-target.mkv"
    target_last = root / "z-target.mkv"
    edit = root / "b-edit.mkv"
    negative = root / "c-negative.mkv"
    encode(target, source, hz)
    shutil.copyfile(target, target_last)
    encode(edit, first + b"".join(frames(881, gap)) + second, hz)
    encode(negative, b"".join(frames(91, query_count)), hz)
    placements = [(0, 930, segment, "Rotate270Clockwise"),
                  (segment + gap, 32, segment, "Identity")]
    return count, query_count, placements, [target, edit, negative], [edit, negative, target_last]


def timed_scan(*args, **kwargs):
    start = time.monotonic()
    report = scan(*args, **kwargs)
    return report, time.monotonic() - start


def run(exe, reference, root, hz=8):
    source, query, placements, target_first, edit_first = fixture(root / "media", hz)
    count = source + 2 * query
    cadences = 2 if hz == 8 else 1
    ordinary_ref, ref_time = timed_scan(reference, target_first, root / "reference", "default", count, True, hz=hz)
    old, old_time = timed_scan(reference, target_first, root / "reference", "replay", count, False, True, hz=hz)
    require(source * query * 8 * cadences > 12_000_000 and not ordinary_ref["matches"] and not old["matches"],
            "previous replay must skip the planted source/edit pair")
    require(old["saturation_replay"]["skipped_budget_pairs"] >= 2, "previous budget skip vanished")
    ordinary, ordinary_time = timed_scan(exe, target_first, root / "ordinary", "default", count, True, hz=hz)
    require(ordinary["matches"] == ordinary_ref["matches"] and ordinary["suppressed_lookups"] == ordinary_ref["suppressed_lookups"] > 0
            and "saturation_replay" not in ordinary, "ordinary matching changed")
    oracle, oracle_time = timed_scan(exe, edit_first, root / "oracle", "default", count, True, hz=hz)
    require(oracle["suppressed_lookups"] == 0, "edit-first oracle must be unsuppressed")
    expected = check(oracle, placements, hz)
    cold, cold_time = timed_scan(exe, target_first, root / "cold", "replay", count, True, True, hz=hz)
    warm, warm_time = timed_scan(exe, target_first, root / "ordinary", "warm-replay", count, False, True, hz=hz)
    for report in (cold, warm):
        require(check(report, placements, hz) == expected, "changed exact unsuppressed verified content")
        stats = report["saturation_replay"]
        require(stats["triggered_long_clips"] == 2 and stats["triggered_short_clips"] == 0
                and stats["histogram_probes"] >= stats["attempted_histogram_pairs"] >= 1
                and stats["added_matches"] == 2 and stats["unresolved"]
                and report["suppressed_lookups"] == ordinary["suppressed_lookups"],
                "unexpected histogram replay provenance")
        require(0 < stats["charged_histogram_probe_work"] <= stats["charged_long_setup_work"]
                <= stats["charged_posting_visits"] <= 12_000_000
                and stats["posting_visits"] <= stats["charged_posting_visits"] - stats["charged_long_setup_work"]
                and 0 < stats["verification_work"] <= 750_000,
                "histogram replay exceeded charged bounds")
    require(cold["matches"] == warm["matches"] and cold["saturation_replay"] == warm["saturation_replay"],
            "warm-cache evidence changed")
    all_payloads = [payloads(root / p / "cache") for p in ("reference", "ordinary", "oracle", "cold")]
    require(all(p == all_payloads[0] for p in all_payloads),
            "replay or sort order changed decoded fingerprint payloads")
    print(f"{source}-frame source, {query}-frame edit: old replay 0 → candidate 2 exact intervals; "
          "retained unique gap, zero negative, identical unsuppressed oracle, zero warm decodes")
    print(f"ordinary suppression {ordinary['suppressed_lookups']}; old replay {old['saturation_replay']}; new replay {warm['saturation_replay']}")
    print(f"wall seconds: previous cold default {ref_time:.3f}, previous warm replay {old_time:.3f}; "
          f"candidate cold default {ordinary_time:.3f}, cold oracle {oracle_time:.3f}, "
          f"cold replay {cold_time:.3f}, warm replay {warm_time:.3f}")



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--reference", required=True, type=Path,
                        help="Build of the preceding bounded longer-query replay (without histogram admission)")
    parser.add_argument("--standard", action="store_true", help="Independent 4 Hz standard-cadence fixture")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="uncopy-histogram-") as temporary:
        run(args.uncopy.resolve(), args.reference.resolve(), Path(temporary), 4 if args.standard else 8)


if __name__ == "__main__":
    main()
