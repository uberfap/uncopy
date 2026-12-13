"""Require preservation of the first measured dense registration gains."""

import argparse
import csv
from pathlib import Path

from check_spatial_matrix import CASES, SEEDS, SIZES


RECOVERED = {(42, 64, "combined"), (42, 128, "combined"), (173, 96, "combined")}
EXPECTED = {(seed, size, case) for seed in SEEDS for size in SIZES for case in CASES}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("matrix", type=Path)
    args = parser.parse_args()
    observed = {}
    with args.matrix.open(newline="", encoding="utf-8") as file:
        for row in csv.DictReader(file):
            key = int(row["seed"]), int(row["size"]), row["case"]
            if key in observed:
                raise ValueError(f"duplicate dense matrix row: {key}")
            observed[key] = row
            if row["dense_wrong"] != "false":
                raise ValueError(f"incorrect accepted dense geometry: {key}")
            if row["case"] == "unrelated" and row["dense_correct"] != "false":
                raise ValueError(f"unrelated dense control accepted: {key}")
            if not (0 <= int(row["proposals"]) <= 4
                    and int(row["coarse_evals"]) <= 8232
                    and int(row["refine_evals"]) <= 972):
                raise ValueError(f"dense proposal budget exceeded: {key}")
    if observed.keys() != EXPECTED:
        raise ValueError("incomplete dense fixture matrix")
    positive = [row for key, row in observed.items() if key[2] != "unrelated"]
    baseline = sum(row["baseline_correct"] == "true" for row in positive)
    union = sum(row["baseline_correct"] == "true" or row["dense_correct"] == "true"
                for row in positive)
    if baseline < 67 or union < 70:
        raise ValueError(f"dense recovery regression: baseline={baseline}, union={union}")
    for key in RECOVERED:
        row = observed[key]
        if row["baseline_correct"] != "true" and row["dense_correct"] != "true":
            raise ValueError(f"lost previously recovered geometry: {key}")
    print(f"Dense matrix: baseline {baseline}/{len(positive)}, union {union}/{len(positive)}")


if __name__ == "__main__":
    main()
