"""Protect individual spatial benchmark cases, not only total recall."""
import argparse
import csv
import itertools
import math
from pathlib import Path

SEEDS = (42, 91, 173)
SIZES = (64, 96, 128)
PROFILES = ("upright", "quarter_turns")
SIMPLE = ("identity", "brightness", "translation", "scale_075",
          "scale_125_crop", "rotation_12")
CASES = SIMPLE + ("rotation_90", "combined", "unrelated")
EXPECTED = set(itertools.product(SEEDS, SIZES, CASES, PROFILES))
REQUIRED_COMBINED = {(42, 64), (91, 64), (91, 96)}


def failures(rows):
    problems = []
    observed = {}
    for row in rows:
        key = (int(row["seed"]), int(row["size"]), row["case"], row["profile"])
        if key in observed:
            problems.append(f"duplicate case: {key}")
        observed[key] = row
    if observed.keys() != EXPECTED:
        problems.append(f"missing cases: {sorted(EXPECTED - observed.keys())}")
        problems.append(f"unexpected cases: {sorted(observed.keys() - EXPECTED)}")
    for key, row in observed.items():
        seed, size, case, profile = key
        fit = int(row["inliers"]) > 0
        error = float(row["max_grid_error_px"]) if row["max_grid_error_px"] else None
        if fit != (error is not None):
            problems.append(f"inconsistent fit and grid error: {key}")
        valid_fit = fit and error is not None and math.isfinite(error) and 0 <= error <= 3
        correct = not fit if case == "unrelated" else valid_fit
        if (row["correct"] == "true") != correct:
            problems.append(f"inconsistent benchmark verdict: {key}")
        if case == "unrelated":
            if fit:
                problems.append(f"unrelated geometry proposal: {key}")
        elif fit and not valid_fit:
            problems.append(f"incorrect geometry proposal: {key}")
        required = (case in SIMPLE or
                    (case == "rotation_90" and profile == "quarter_turns") or
                    (case == "combined" and profile == "upright" and
                     (seed, size) in REQUIRED_COMBINED))
        if required and not valid_fit:
            problems.append(f"required positive missing: {key}")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("matrix", type=Path)
    args = parser.parse_args()
    with args.matrix.open(newline="", encoding="utf-8") as file:
        rows = list(csv.DictReader(file))
    problems = failures(rows)
    for problem in problems:
        print(problem)
    if not problems:
        print(f"Spatial matrix passed individual gates ({len(rows)} rows)")
    return int(bool(problems))


if __name__ == "__main__":
    raise SystemExit(main())
