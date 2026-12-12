#!/usr/bin/env python3
"""Investigate weak detail agreement with a held-out, shared time offset."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import math
import statistics
import subprocess
import sys

from detail_probe import (filter_graph, frame, gradients, mae, selections,
                          source_path)
from evidence import read_json, require


def offsets(hz):
    require(type(hz) is int and hz > 0, "invalid sampling cadence")
    return [i / (2 * hz) for i in (-2, -1, 0, 1, 2)]


def measures(left, right, left_gradient):
    right_gradient = gradients(right)
    aa = sum(v*v for v in left_gradient)
    bb = sum(v*v for v in right_gradient)
    denom = math.sqrt(aa * bb)
    return {
        "gradient_cosine": (
            sum(a*b for a, b in zip(left_gradient, right_gradient, strict=True))
            / denom if denom else None
        ),
        "rgb_mae_128": mae(left, right),
    }


def summarize(samples):
    result = {"sample_count": len(samples)}
    for key in ("gradient_cosine", "rgb_mae_128"):
        values = [s[key] for s in samples if s[key] is not None]
        result[key] = statistics.median(values) if len(values) == len(samples) and values else None
    return result


def choose(trials):
    """Choose using calibration only; identical supports are required."""
    eligible = [t for t in trials if t["complete"]
                and t["calibration"]["gradient_cosine"] is not None]
    if len(eligible) != len(trials):
        return None
    return max(eligible, key=lambda t: (
        t["calibration"]["gradient_cosine"], -abs(t["offset_seconds"]),
        -t["offset_seconds"]))


def refine(item, baseline, right_duration, decoder=frame):
    index, verdict, m = item
    result = {"match_index": index, "verdict": verdict,
              "original_gradient_cosine": baseline["median"]["gradient_cosine"],
              "sampling_hz": m["sampling_hz"], "trials": [], "complete": False}
    try:
        require(m.get("overlay") is None, "overlay verification unsupported")
        shifts = offsets(m["sampling_hz"])
        aligned = {tuple(p) for p in m["aligned_positions"]}
        samples = [(s["left_time"], s["right_time"]) for s in baseline["samples"]]
        require(len(set(samples)) == len(samples)
                and all(p in aligned for p in samples), "baseline timestamps differ")
        # Use precisely the same timestamp pairs for all tested shifts.
        common = [(a, b) for a, b in samples
                  if 0 <= b + shifts[0] and b + shifts[-1] < right_duration]
        result["baseline_samples"] = len(samples)
        result["common_samples"] = len(common)
        require(len(common) >= 4, "insufficient common samples")
        left, right = source_path(m["left"]), source_path(m["right"])
        lf = filter_graph(m["left_region"], m["transform"])
        rf = filter_graph(m["right_region"], "Identity")
        # Decode each left frame only once. Never independently optimize time
        # for each sample; one offset must explain the entire alignment.
        left_frames = []
        for a, _ in common:
            image = decoder(left, a, lf)
            left_frames.append((image, gradients(image)))
        for shift in shifts:
            trial = {"offset_seconds": shift, "samples": [], "complete": True}
            for j, ((a, b), (image, edge)) in enumerate(zip(common, left_frames, strict=True)):
                try:
                    other = decoder(right, b + shift, rf)
                    trial["samples"].append({
                        "left_time": a, "right_time": b + shift,
                        "partition": "calibration" if j % 2 == 0 else "validation",
                        **measures(image, other, edge)
                    })
                except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
                    trial["complete"] = False
                    trial["error"] = type(exc).__name__
            for part in ("calibration", "validation"):
                trial[part] = summarize([s for s in trial["samples"]
                                         if s["partition"] == part])
            result["trials"].append(trial)
        best = choose(result["trials"])
        zero = next(t for t in result["trials"] if t["offset_seconds"] == 0)
        if best is not None:
            result["chosen_offset_seconds"] = best["offset_seconds"]
            result["calibration_gradient_cosine"] = best["calibration"]["gradient_cosine"]
            result["validation_gradient_cosine"] = best["validation"]["gradient_cosine"]
            result["baseline_validation_gradient_cosine"] = zero["validation"]["gradient_cosine"]
            a, b = result["validation_gradient_cosine"], result["baseline_validation_gradient_cosine"]
            if a is not None and b is not None:
                result["validation_gain"] = a - b
                result["complete"] = True
        if not result["complete"]:
            result["error"] = "incomplete_or_uninformative_trials"
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
        # Keep the exported data path-free.
        result["error"] = type(exc).__name__
    return result


def select(report, review, detail, maximum):
    require(detail["schema_version"] == 1, "unsupported detail schema")
    require(math.isfinite(maximum) and -1 <= maximum <= 1, "invalid cosine cutoff")
    labeled = {i: (i, v, m) for i, v, m in selections(report, review)}
    by_index = {}
    for d in detail["records"]:
        i = d["match_index"]
        require(type(i) is int and i in labeled and i not in by_index,
                "unexpected or repeated detail index")
        require(d["verdict"] == labeled[i][1], "detail/review verdict differs")
        by_index[i] = d
    require(set(by_index) == set(labeled), "detail and review record sets differ")
    selected = []
    skipped = []
    for i, d in sorted(by_index.items()):
        if not d["complete"] or d.get("median", {}).get("gradient_cosine") is None:
            skipped.append(i)
        elif d["median"]["gradient_cosine"] < maximum:
            selected.append((labeled[i], d))
    return selected, skipped


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report")
    parser.add_argument("review")
    parser.add_argument("detail")
    parser.add_argument("--output", required=True, help="new JSON, never overwritten")
    parser.add_argument("--max-cosine", type=float, default=0.6,
                        help="investigate complete baseline records below this similarity")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    try:
        require(1 <= args.jobs <= 8, "jobs must be 1–8")
        with open(args.report, "rb") as f:
            digest = hashlib.file_digest(f, "sha256").hexdigest()
        detail = read_json(args.detail)
        require(detail["report_sha256"] == digest, "detail was produced from a different report")
        report, review = read_json(args.report), read_json(args.review)
        items, skipped = select(report, review, detail, args.max_cosine)
        durations = {v["path"]: v["duration_seconds"] for v in report["videos"]}
        require(bool(items), "no weak-agreement records selected")
        with open(args.output, "x", encoding="utf-8") as output:
            results = []
            with ThreadPoolExecutor(max_workers=args.jobs) as pool:
                tasks = [pool.submit(refine, item, d, durations[item[2]["right"]])
                         for item, d in items]
                for task in as_completed(tasks):
                    value = task.result()
                    results.append(value)
                    print(f"{len(results)}/{len(items)} alignments — "
                          f"index {value['match_index']}, complete={value['complete']}",
                          file=sys.stderr, flush=True)
            results.sort(key=lambda r: r["match_index"])
            counts = {v: {"selected": sum(r["verdict"] == v for r in results),
                          "complete": sum(r["verdict"] == v and r["complete"] for r in results)}
                      for v in ("confirmed", "false_positive")}
            json.dump({"schema_version": 1, "report_sha256": digest,
                       "maximum_baseline_cosine": args.max_cosine, "summary": counts,
                       "skipped_uninformative_indices": skipped, "records": results,
                       "note": "Experimental fixed right-time correction, chosen on alternating "
                               "calibration samples and checked on validation samples; no classification."},
                      output, indent=2, allow_nan=False)
            output.write("\n")
        print(json.dumps(counts, indent=2))
        return 0 if all(r["complete"] for r in results) else 1
    except (OSError, ValueError, TypeError, KeyError, OverflowError) as exc:
        print(f"detail_refine: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
