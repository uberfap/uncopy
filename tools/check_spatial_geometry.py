"""Compare bounded experimental retrieval and geometry profiles without hiding misses."""

import argparse
import csv
from pathlib import Path
import sys


CASES = {
    "identity", "rotate_resize", "crop_rotate", "combined_heavy",
    "anchor_decoy", "shared_border", "rotate_180", "portrait_in_landscape",
    "offcenter_crop", "reverse_time",
}
EXPECTED = {(str(seed), case) for seed in (42, 173) for case in CASES}
PROFILES = {
    "baseline": ("0", "0", "0"),
    "dense": ("1", "0", "0"),
    "pool": ("0", "1", "0"),
    "sequence_dense": ("1", "0", "1"),
}
NEGATIVES = {"anchor_decoy", "shared_border", "reverse_time"}


def read(path, profile):
    result = {}
    with path.open(newline="", encoding="utf-8") as file:
        for row in csv.DictReader(file):
            key = row["seed"], row["case"]
            if key in result:
                raise ValueError(f"{profile}: duplicate case {key}")
            if tuple(row[k] for k in ("dense", "pool", "sequence")) != PROFILES[profile]:
                raise ValueError(f"{profile}: wrong profile flags {key}")
            expected_positive = row["case"] not in NEGATIVES
            if int(row["positive"]) != expected_positive:
                raise ValueError(f"{profile}: wrong fixture label {key}")
            if not expected_positive and int(row["accepted_windows"]):
                raise ValueError(f"{profile}: accepted control {key}")
            if profile == "dense" and row["case"] == "crop_rotate" and row["expected_native_verified"] != "1":
                raise ValueError(f"{profile}: lost confirmed crop/rotation recovery {key}")
            if profile == "dense" and row["case"] == "portrait_in_landscape" and row["expected_native_verified"] != "1":
                raise ValueError(f"{profile}: lost confirmed portrait recovery {key}")
            if profile == "sequence_dense" and expected_positive:
                if row["expected_start_retained"] != "1":
                    raise ValueError(f"{profile}: lost confirmed retrieval {key}")
                if row["case"] != "combined_heavy" and row["expected_native_verified"] != "1":
                    raise ValueError(f"{profile}: lost confirmed verification {key}")
            starts = split(row["candidate_starts"])
            if len(starts) != int(row["candidates"]) or len(set(starts)) != len(starts):
                raise ValueError(f"{profile}: candidate count mismatch {key}")
            accepted(row)
            result[key] = row
    if result.keys() != EXPECTED:
        raise ValueError(f"{profile}: incomplete or unexpected case inventory")
    return result


def split(value):
    return value.split(";") if value else []


def accepted(row):
    starts = split(row["accepted_starts"])
    offsets = split(row["offsets"])
    models = split(row["models"])
    if not (len(starts) == len(offsets) == len(models) == int(row["accepted_windows"])):
        raise ValueError("inconsistent accepted model evidence")
    if len(set(starts)) != len(starts) or not set(starts) <= set(split(row["candidate_starts"])):
        raise ValueError("unexpected accepted candidate start")
    return dict(zip(starts, zip(offsets, models)))


def summarize(profile, rows):
    positives = [row for row in rows.values() if row["positive"] == "1"]
    negatives = [row for row in rows.values() if row["positive"] == "0"]
    return {
        "profile": profile,
        "positive_cases": len(positives),
        "retrieved": sum(int(row["expected_start_retained"]) for row in positives),
        "verified": sum(int(row["expected_native_verified"]) for row in positives),
        "negative_cases": len(negatives),
        "accepted_negative_windows": sum(int(row["accepted_windows"]) for row in negatives),
        "candidates": sum(int(row["candidates"]) for row in rows.values()),
        "dense_models": sum(int(row["dense_models"]) for row in rows.values()),
        "pooled_models": sum(int(row["pooled_models"]) for row in rows.values()),
        "retrieval_s": f'{sum(float(row["retrieval_s"]) for row in rows.values()):.6f}',
        "wall_s": f'{sum(float(row["wall_s"]) for row in rows.values()):.6f}',
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("dense", type=Path)
    parser.add_argument("pool", type=Path)
    parser.add_argument("sequence_dense", type=Path)
    args = parser.parse_args()
    baseline = read(args.baseline, "baseline")
    summaries = [summarize("baseline", baseline)]
    for profile in ("dense", "pool", "sequence_dense"):
        current = read(getattr(args, profile), profile)
        if profile != "sequence_dense":
            for key, old in baseline.items():
                new = current[key]
                if old["candidate_starts"] != new["candidate_starts"]:
                    raise ValueError(f"{profile}: geometry fallback changed shortlist {key}")
                for start, evidence in accepted(old).items():
                    if accepted(new).get(start) != evidence:
                        raise ValueError(f"{profile}: lost/changed baseline evidence {key}/{start}")
        summaries.append(summarize(profile, current))
    writer = csv.DictWriter(sys.stdout, fieldnames=list(summaries[0]))
    writer.writeheader()
    writer.writerows(summaries)


if __name__ == "__main__":
    main()
