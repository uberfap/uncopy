#!/usr/bin/env python3
"""Measure high-resolution evidence on reviewed alignments; never filter matches."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import hashlib
import json
import math
from pathlib import Path
import statistics
import subprocess
import sys

from evidence import read_json, report_schema, require

SIDE = 128
BYTES = SIDE * SIDE * 3
TRANSFORMS = {
    "Identity": "",
    "Rotate90Clockwise": ",transpose=clock",
    "Rotate180": ",hflip,vflip",
    "Rotate270Clockwise": ",transpose=cclock",
    "ReflectHorizontal": ",hflip",
    "ReflectVertical": ",vflip",
    "ReflectMainDiagonal": ",transpose=clock,hflip",
    "ReflectAntiDiagonal": ",transpose=clock,vflip",
}


def filter_graph(region, transform):
    # The report regions use the scanner's normalized 64x64 grid.
    x, y, w, h = (region[k] for k in ("x", "y", "width", "height"))
    require(all(type(v) is int for v in (x, y, w, h)), "invalid region")
    require(0 <= x < x + w <= 64 and 0 <= y < y + h <= 64, "invalid region")
    require(transform in TRANSFORMS, "unknown transform")
    if (x, y, w, h) == (0, 0, 64, 64):
        return f"format=rgb24,scale={SIDE}:{SIDE}:flags=area,setsar=1" + TRANSFORMS[transform]
    return ("format=rgb24,scale=256:256:flags=area,"
            f"crop={w*4}:{h*4}:{x*4}:{y*4},"
            f"scale={SIDE}:{SIDE}:flags=area,setsar=1" + TRANSFORMS[transform])


def source_path(value):
    p = Path(value)
    require(p.is_absolute(), "source path must be absolute")
    # Windows extended drive paths are accepted; reject UNC/network syntax.
    require(not str(p).startswith(("\\\\", "//")) or
            (str(p).startswith("\\\\?\\") and len(p.drive) == 6 and
             p.drive[-1] == ":"), "network paths are not supported")
    require(p.is_file(), "source file unavailable")
    return p


def frame(path, time, graph):
    require(math.isfinite(time) and time >= 0, "invalid sample time")
    # Report PTS is rounded to microseconds. A tiny negative bias avoids
    # crossing an exact frame boundary due to rounding. Seeks remain approximate.
    args = ["ffmpeg", "-nostdin", "-hide_banner", "-v", "error",
            "-filter_threads", "1", "-threads", "1",
            "-protocol_whitelist", "file",
            "-ss", f"{max(0, time - 0.000002):.6f}", "-i", str(path),
            "-map", "0:V:0", "-an", "-sn", "-dn", "-frames:v", "1",
            "-vf", graph, "-pix_fmt", "rgb24", "-threads", "1",
            "-f", "rawvideo", "pipe:1"]
    result = subprocess.run(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, timeout=15, check=False)
    require(result.returncode == 0 and len(result.stdout) == BYTES,
            "FFmpeg did not return a complete frame")
    return result.stdout


def downsample(frame, side):
    step = SIDE // side
    stride = SIDE * 3
    return [sum(frame[(y*step+dy)*stride+(x*step+dx)*3+c]
                for dy in range(step) for dx in range(step)) / (step*step)
            for y in range(side) for x in range(side) for c in range(3)]


def mae(a, b):
    return sum(abs(x-y) for x, y in zip(a, b, strict=True)) / len(a)


def gradients(frame):
    # Luma-like intensity differences, preserving signed edge direction.
    luma = [(77*frame[i]+150*frame[i+1]+29*frame[i+2])/256
            for i in range(0, len(frame), 3)]
    result = []
    for y in range(SIDE):
        for x in range(SIDE):
            i = y*SIDE+x
            if x+1 < SIDE:
                result.append(luma[i+1]-luma[i])
            if y+1 < SIDE:
                result.append(luma[i+SIDE]-luma[i])
    return result


def metrics(a, b):
    require(len(a) == len(b) == BYTES, "invalid frame size")
    low = mae(downsample(a, 16), downsample(b, 16))
    high = mae(a, b)
    ga, gb = gradients(a), gradients(b)
    aa, bb = sum(x*x for x in ga), sum(y*y for y in gb)
    denom = math.sqrt(aa*bb)
    return {
        "rgb_mae_16": low,
        "rgb_mae_64": mae(downsample(a, 64), downsample(b, 64)),
        "rgb_mae_128": high,
        "detail_excess_128_minus_16": max(0.0, high-low),
        "gradient_mae": mae(ga, gb),
        "gradient_cosine": sum(x*y for x, y in zip(ga, gb, strict=True))/denom if denom else None,
        "gradient_energy": math.sqrt((aa+bb)/(2*len(ga))),
    }


def positions(aligned, count):
    require(bool(aligned), "no aligned positions")
    n = min(count, len(aligned))
    # Midpoints of equal-sized index strata; no extrapolated timestamps.
    return [aligned[((2*i+1)*len(aligned))//(2*n)] for i in range(n)]


def load_report_bytes(path):
    # Parse and hash the same immutable byte snapshot; do not reopen after
    # parsing, since the report could have changed between the two reads.
    raw = Path(path).read_bytes()
    return json.loads(raw), hashlib.sha256(raw).hexdigest()


def selections(report, review, report_sha256=None):
    report_schema(report)
    if "source_report_sha256" in review:
        expected = review["source_report_sha256"]
        require(isinstance(expected, str) and len(expected) == 64 and
                all(c in "0123456789abcdef" for c in expected) and
                expected == report_sha256, "review belongs to different report bytes")
    elif "source_report_blake3" in review:
        # The standard-library-only Python tool cannot verify BLAKE3.
        raise ValueError("review has no SHA-256 identity; re-export from the current desktop reviewer")

    require(review["review_schema_version"] == 1, "unsupported review schema")
    require(review["source_match_count"] == len(report["matches"]), "report match count differs")
    seen = set()
    for d in review["decisions"]:
        i = d["match_index"]
        require(type(i) is int and 0 <= i < len(report["matches"]) and i not in seen,
                "invalid or repeated review index")
        seen.add(i)
        m = report["matches"][i]
        require(all(d[k] == m[k] for k in ("left", "right", "transform", "spatial_match")),
                f"alignment identity mismatch at index {i}")
        for k in ("rate", "offset_seconds", "mean_rgb_error"):
            require(math.isclose(d[k], m[k], rel_tol=1e-10, abs_tol=1e-8),
                    f"alignment numeric mismatch at index {i}")
        for k in ("left_interval", "right_interval"):
            require(len(d[k]) == 2 and all(math.isclose(v, m[k][name], rel_tol=1e-10, abs_tol=1e-8)
                    for v, name in zip(d[k], ("start_seconds", "end_seconds"), strict=True)),
                    f"alignment interval mismatch at index {i}")
        require(d["verdict"] in ("confirmed", "false_positive", "uncertain"),
                "unknown verdict")
        if d["verdict"] != "uncertain":
            yield i, d["verdict"], m


def probe(item, count):
    i, verdict, m = item
    result = {"match_index": i, "verdict": verdict,
              "original_rgb_error": m["mean_rgb_error"],
              "original_score": m["review"]["score"],
              "original_motion": m["motion"],
              "sampling_hz": m["sampling_hz"],
              "transform": m["transform"], "spatial_match": m["spatial_match"],
              "aligned_samples": len(m["aligned_positions"]), "samples": []}
    try:
        # Overlay exclusions are not implemented by this probe.
        require(m.get("overlay") is None, "overlay verification unsupported")
        left, right = source_path(m["left"]), source_path(m["right"])
        lf = filter_graph(m["left_region"], m["transform"])
        rf = filter_graph(m["right_region"], "Identity")
        for a, b in positions(m["aligned_positions"], count):
            try:
                vals = metrics(frame(left, a, lf), frame(right, b, rf))
                result["samples"].append({"left_time": a, "right_time": b, **vals})
            except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
                result.setdefault("failed_samples", 0)
                result["failed_samples"] += 1
                result["last_error"] = type(exc).__name__
        require(bool(result["samples"]), "no successful frame pairs")
        result["median"] = {}
        for key in metrics_keys:
            values = [v[key] for v in result["samples"] if v[key] is not None]
            result["median"][key] = statistics.median(values) if values else None
        result["complete"] = len(result["samples"]) == len(positions(m["aligned_positions"], count))
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
        # No raw FFmpeg error, filename or review note in the diagnostic output.
        result["error"] = type(exc).__name__
        result["complete"] = False
    return result


metrics_keys = ("rgb_mae_16", "rgb_mae_64", "rgb_mae_128",
                "detail_excess_128_minus_16", "gradient_mae",
                "gradient_cosine", "gradient_energy")


def summary(records):
    out = {}
    for verdict in ("confirmed", "false_positive"):
        group = [r for r in records if r["verdict"] == verdict]
        ok = [r for r in group if r["complete"]]
        out[verdict] = {"requested": len(group), "complete": len(ok)}
        for key in metrics_keys:
            vals = [r["median"][key] for r in ok if r["median"][key] is not None]
            out[verdict][key] = ({"min": min(vals), "median": statistics.median(vals),
                                  "max": max(vals)} if vals else None)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report")
    parser.add_argument("review")
    parser.add_argument("--output", required=True, help="new JSON file; never overwritten")
    parser.add_argument("--samples", type=int, default=7)
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    try:
        require(1 <= args.samples <= 32 and 1 <= args.jobs <= 8, "samples 1–32, jobs 1–8")
        report, digest = load_report_bytes(args.report)
        review = read_json(args.review)
        items = list(selections(report, review, digest))
        require(bool(items), "no confirmed or false-positive decisions")
        # No filenames in stdout or exported diagnostics. The digest identifies
        # exact input report bytes, not source media.
        with open(args.output, "x", encoding="utf-8") as output:
            results = []
            with ThreadPoolExecutor(max_workers=args.jobs) as pool:
                tasks = [pool.submit(probe, item, args.samples) for item in items]
                for task in as_completed(tasks):
                    value = task.result()
                    results.append(value)
                    print(f"{len(results)}/{len(items)} alignments — "
                          f"index {value['match_index']}, {len(value['samples'])} frame pairs",
                          file=sys.stderr, flush=True)
            results.sort(key=lambda r: r["match_index"])
            stats = summary(results)
            json.dump({"schema_version": 1, "report_sha256": digest,
                       "samples_per_alignment": args.samples,
                       "summary": stats, "records": results,
                       "note": "Experimental approximate seeks; no classification or threshold applied."},
                      output, indent=2, allow_nan=False)
            output.write("\n")
        print(json.dumps(stats, indent=2, allow_nan=False))
        return 0 if all(r["complete"] for r in results) else 1
    except (OSError, ValueError, TypeError, KeyError, OverflowError) as exc:
        print(f"detail_probe: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
