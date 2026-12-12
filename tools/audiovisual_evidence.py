#!/usr/bin/env python3
"""Associate independent visual and acoustic evidence; never infer track equality."""
import argparse
from collections import defaultdict
import json
import math
from pathlib import Path

from evidence import alignment, finite, interval, pair_key, report_schema, require


def audio_schema(report):
    require(report.get("schema_version") == 1
            and report.get("audio_evidence_only") is True
            and report.get("time_origin") == "decoded_pcm",
            "expected schema-1 decoded-PCM acoustic report")
    return report


def visual_record(item):
    key, value = alignment(
        item["left"], item["right"], interval(item["left_interval"]),
        interval(item["right_interval"]), item["rate"], item["offset_seconds"])
    return key, value[:4]


def audio_record(item, origins):
    a, b = finite(item["left_start_seconds"]), finite(item["right_start_seconds"])
    duration = finite(item["duration_seconds"])
    require(a >= 0 and b >= 0 and duration > 0, "invalid acoustic interval")
    left, right = item["left"], item["right"]
    key = pair_key(left, right)
    if origins is None or any(path not in origins for path in key):
        return key, None
    # Origin correction: first decoded PCM sample expressed in seconds
    # relative to the first decoded video frame of the same file.
    a += finite(origins[left])
    b += finite(origins[right])
    if left != key[0]:
        a, b = b, a
    return key, ((a, a + duration), (b, b + duration), 1.0, b - a)


def temporal_agreement(visual, acoustic, tolerance):
    if acoustic is None:
        return {"status": "origins_unknown"}
    (va, vb), (vc, vd), rate, offset = visual
    (aa, ab), (ac, ad), _, audio_offset = acoustic
    if rate <= 0:
        return {"status": "unsupported_visual_time_map"}
    # Restrict to a common left-time domain on which both reports cover
    # both timelines. Do not extrapolate beyond reported intervals.
    low = max(va, aa, (vc - offset) / rate, ac - audio_offset)
    high = min(vb, ab, (vd - offset) / rate, ad - audio_offset)
    if high <= low:
        return {"status": "no_common_time_span"}
    first = abs((rate - 1) * low + offset - audio_offset)
    last = abs((rate - 1) * high + offset - audio_offset)
    residual = max(first, last)
    return {
        "status": "time_maps_agree" if residual <= tolerance else "time_maps_differ",
        "common_left_span_seconds": [low, high],
        "common_duration_seconds": high - low,
        "max_time_map_residual_seconds": residual,
    }


def associate(visual, audio, origins=None, tolerance=0.15):
    report_schema(visual)
    audio_schema(audio)
    tolerance = finite(tolerance)
    require(tolerance >= 0, "tolerance must be nonnegative")
    if origins is not None:
        require(isinstance(origins, dict), "origins must be a path-to-seconds object")
        for path, value in origins.items():
            require(isinstance(path, str) and path, "invalid origin path")
            finite(value)
    vp, ap = defaultdict(list), defaultdict(list)
    for i, item in enumerate(visual["matches"]):
        key, record = visual_record(item)
        vp[key].append((i, record))
    for i, item in enumerate(audio["matches"]):
        key, record = audio_record(item, origins)
        ap[key].append((i, record))
    pairs = []
    counts = {"both": 0, "visual_only": 0, "audio_only": 0}
    agreeing_pairs = 0
    for key in sorted(vp.keys() | ap.keys()):
        vi, ai = vp.get(key, []), ap.get(key, [])
        status = "both" if vi and ai else "visual_only" if vi else "audio_only"
        counts[status] += 1
        # Keep a single best agreeing association per visual record, without
        # constructing the entire Cartesian product in the output.
        associations = []
        if origins is not None and all(path in origins for path in key):
            for i, vr in vi:
                best = None
                for j, ar in ai:
                    result = temporal_agreement(vr, ar, tolerance)
                    if result["status"] != "time_maps_agree":
                        continue
                    rank = (result["common_duration_seconds"],
                            -result["max_time_map_residual_seconds"], -j)
                    if best is None or rank > best[0]:
                        best = (rank, j, result)
                if best is not None:
                    associations.append({"visual_match_index": i, "audio_match_index": best[1],
                                         **best[2]})
        agreeing_pairs += bool(associations)
        pairs.append({"visual_match_indices": [i for i, _ in vi],
                      "audio_match_indices": [i for i, _ in ai],
                      "status": status, "time_map_associations": associations})
    return {
        "schema_version": 1,
        "independent_evidence": True,
        "origin_mode": "provided" if origins is not None else "unknown",
        "tolerance_seconds": tolerance,
        "pair_counts": counts,
        "pairs_with_time_map_agreement": agreeing_pairs,
        "visual_issue_count": len(visual.get("issues", [])),
        "audio_issue_count": len(audio.get("issues", [])),
        "pairs": pairs,
        "note": "Match indices refer to the unchanged input reports. Pair overlap is not "
                "synchronization. No match is proof of absence; no deletion advice.",
    }


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("visual", type=Path)
    parser.add_argument("audio", type=Path)
    parser.add_argument("--origins", type=Path,
                        help="JSON mapping exact report paths to PCM origin in video time")
    parser.add_argument("--tolerance", type=float, default=0.15)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("output already exists")
    try:
        result = associate(read(args.visual), read(args.audio),
                           read(args.origins) if args.origins else None, args.tolerance)
        with args.output.open("x", encoding="utf-8") as file:
            json.dump(result, file, indent=2, allow_nan=False)
            file.write("\n")
        print(json.dumps({key: value for key, value in result.items() if key != "pairs"},
                         indent=2))
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
