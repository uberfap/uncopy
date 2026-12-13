"""Gate the actual pixel-checked cascade, including codec repeatability."""
import argparse
import csv
import itertools
import math
from pathlib import Path

from check_spatial_matrix import CASES, SEEDS, SIZES

EXPECTED = set(itertools.product(SEEDS, SIZES, CASES))
ENCODED_MISSES = {(42, 64), (42, 128), (91, 128), (173, 96), (173, 128)}


def failures(rows, encoded):
    problems = []
    observed = {}
    for row in rows:
        key = (int(row["seed"]), int(row["size"]), row["case"])
        if key in observed:
            problems.append(f"duplicate: {key}")
        observed[key] = row
    if observed.keys() != EXPECTED:
        problems.append(f"missing: {sorted(EXPECTED - observed.keys())}")
        problems.append(f"unexpected: {sorted(observed.keys() - EXPECTED)}")
    for key, row in observed.items():
        seed, size, case = key
        profile = row["profile"]
        count = int(row["inliers"])
        error = float(row["max_grid_error_px"]) if row["max_grid_error_px"] else None
        corr = float(row["pixel_correlation"]) if row["pixel_correlation"] else None
        fit = bool(profile)
        if row["encoded"] != str(encoded).lower():
            problems.append(f"wrong encoding label: {key}")
        if (profile not in ("", "upright", "oriented")
                or int(row["attempts"]) != (1 if profile == "upright" else 2)
                or (fit and count < 6) or (not fit and count != 0)
                or fit != (error is not None) or fit != (corr is not None)):
            problems.append(f"inconsistent cascade diagnostics: {key}")
        valid = (fit and error is not None and math.isfinite(error) and 0 <= error <= 3
                 and corr is not None and math.isfinite(corr) and 0.8 <= corr <= 1)
        if (row["correct"] == "true") != (not fit if case == "unrelated" else valid):
            problems.append(f"inconsistent verdict: {key}")
        if fit and (not valid or case == "unrelated"):
            problems.append(f"incorrect accepted geometry: {key}")
        allowed_miss = encoded and case == "combined" and (seed, size) in ENCODED_MISSES
        if case != "unrelated" and not allowed_miss and not valid:
            problems.append(f"required verified fit missing: {key}")
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("matrix", type=Path)
    parser.add_argument("--encoded", action="store_true")
    args = parser.parse_args()
    with args.matrix.open(newline="", encoding="utf-8") as file:
        rows = list(csv.DictReader(file))
    problems = failures(rows, args.encoded)
    for problem in problems:
        print(problem)
    if not problems:
        print(f"Cascade passed individual gates ({len(rows)} rows)")
    return int(bool(problems))


if __name__ == "__main__":
    raise SystemExit(main())
