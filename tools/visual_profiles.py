#!/usr/bin/env python3
"""Measure visual transformation coverage on deterministic generated footage."""
import argparse
import json
import math
from pathlib import Path
import random
import subprocess
import tempfile

from evidence import alignment, compatible, predicted

DURATION = 8.0
FPS = 8
WIDTH, HEIGHT = 96, 64
# name, FFmpeg filter, left-to-right time-map rate, offset, target duration
VARIANTS = (
    ("identity", "null", 1.0, 0.0, DURATION),
    ("resize_reencode", "scale=72:48", 1.0, 0.0, DURATION),
    ("quarter_turn", "transpose=clock", 1.0, 0.0, DURATION),
    ("fixed_crop", "crop=72:48:12:8", 1.0, 0.0, DURATION),
    ("overlay", "drawbox=x=0:y=0:w=24:h=16:color=black:t=fill", 1.0, 0.0, DURATION),
    ("color_grade", "eq=brightness=0.10:contrast=1.2:saturation=0.4:gamma=0.8",
     1.0, 0.0, DURATION),
    ("grayscale", "hue=s=0", 1.0, 0.0, DURATION),
    ("crop_overlay", "crop=72:48:12:8,drawbox=x=0:y=0:w=18:h=12:color=black:t=fill",
     1.0, 0.0, DURATION),
    ("crop_pad", "crop=72:48:12:8,pad=96:64:12:8:color=black", 1.0, 0.0, DURATION),
    ("arbitrary_rotation", "rotate=0.18:fillcolor=black", 1.0, 0.0, DURATION),
    ("speed_2x", "setpts=0.5*PTS,fps=8", 0.5, 0.0, DURATION / 2),
    ("crop_speed_2x", "crop=72:48:12:8,setpts=0.5*PTS,fps=8",
     0.5, 0.0, DURATION / 2),
    ("reverse", "reverse", -1.0, DURATION - 1 / FPS, DURATION),
)
# Trim before transforming. Keep truth in original source coordinates.
SHORT = {
    "short_angle": (1.5, 6.5, "rotate=-0.43:fillcolor=black", 1.0, -1.5, 5.0),
    "short_steep": (1.5, 6.5, "rotate=0.75:fillcolor=black", 1.0, -1.5, 5.0),
    "short_turn": (1.5, 6.5, "transpose=clock", 1.0, -1.5, 5.0),
    "short_reverse": (1.5, 6.5, "reverse", -1.0, 6.5 - 1/FPS, 5.0),
    "short_gray": (1.0, 7.0, "hue=s=0", 1.0, -1.0, 6.0),
    "short_crop_pad": (1.5, 6.5, "crop=72:48:12:8,pad=96:64:12:8:black", 1.0, -1.5, 5.0),
    "short_crop_speed": (1.0, 7.0, "crop=72:48:12:8,setpts=0.5*PTS,fps=8", 0.5, -0.5, 3.0),
}
# Expected compared regions in source, target order. For shifted insets
# the outer cells mix foreground with background and must be excluded.
LOCAL = {
    "short_inset": ((0, 0, 64, 64), (24, 8, 32, 32)),
    "shifted_inset": ((2, 4, 56, 56), (24, 12, 28, 28)),
    "two_crops": ((16, 16, 48, 48), (0, 0, 48, 48)),
    "shifted_crops": ((14, 13, 50, 51), (0, 0, 50, 51)),
}
ANGLES = {"arbitrary_rotation": 0.18, "short_angle": -0.43, "short_steep": 0.75}
NEGATIVES = {"frozen_in_corner", "shared_center", "unrelated", "unrelated_pad", "frozen"}

PROFILES = {
    "dense": ["--sampling", "dense"],
    "photometric": ["--sampling", "dense", "--photometric-search"],
    "local": ["--sampling", "dense", "--local-search"],
    "rotation": ["--sampling", "dense", "--rotation-search"],
    "reverse": ["--sampling", "dense", "--reverse-search"],
    "extended": ["--sampling", "dense", "--crop-search", "--overlay-search", "--rate-search"],
}


def run(args):
    result = subprocess.run([str(x) for x in args], capture_output=True, timeout=180)
    if result.returncode:
        raise RuntimeError(f"generated command failed ({result.returncode}): "
                           + result.stderr.decode(errors="replace")[-2000:])


def encode_source(path, seed):
    rng = random.Random(seed)
    raw = path.with_suffix(".rgb")
    with raw.open("wb") as file:
        for _ in range(round(DURATION * FPS) // 4):
            cells = [bytes(rng.randrange(16, 240) for _ in range(3)) for _ in range(24)]
            frame = b"".join(cells[(y // 16) * 6 + x // 16]
                             for y in range(HEIGHT) for x in range(WIDTH))
            file.write(frame * 4)
    run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
         "-video_size", f"{WIDTH}x{HEIGHT}", "-framerate", FPS, "-i", raw,
         "-c:v", "mpeg4", "-q:v", "3", path])
    raw.unlink()


def check_pair(report, rate, offset, duration, name):

    if (report.get("schema_version") != 1
            or report.get("visual_evidence_only") is not True):
        raise ValueError("unexpected visual schema")
    if report["issues"] or report["partial_videos"] or len(report["videos"]) != 2:
        raise RuntimeError("generated visual pair not fully decoded")
    paths = {Path(v["path"]).name: v["path"] for v in report["videos"]}
    source, target = paths["a.mp4"], paths["b.mp4"]
    span = SHORT[name][:2] if name in SHORT else (0.0, DURATION)
    if name.endswith("_inset"):
        span = (1.5, 6.5)
    turn = "Rotate90Clockwise" if name in ("quarter_turn", "short_turn") else None
    crop = name in ("crop_pad", "crop_speed_2x", "short_crop_pad", "short_crop_speed")
    _, truth = alignment(source, target, span, (0.0, duration), rate, offset,
                         turn or ("Identity" if crop else None), "Crop" if crop else None)

    def geometry(item):
        if name in LOCAL:
            for side in ("left", "right"):
                region = item[side + "_region"]
                expected = LOCAL[name][int(item[side] == target)]
                if any(abs(region[k] - v) > 2
                       for k, v in zip(("x", "y", "width", "height"), expected)):
                    return False
            return item["spatial_match"] == "Crop" and item["transform"] == "Identity"
        if not crop:
            return True
        for side in ("left", "right"):
            region = item[side + "_region"]
            padded = name in ("crop_pad", "short_crop_pad")
            expected = (8, 8, 48, 48) if padded or item[side] == source else (0, 0, 64, 64)
            if any(abs(region[k] - v) > 2
                   for k, v in zip(("x", "y", "width", "height"), expected)):
                return False
        return True

    def aligned(item):
        key, (candidate, _) = predicted(item)
        return (key == tuple(sorted((source, target))) and geometry(item)
                and compatible(candidate, truth, 0.5, 0.5))

    local = report.get("local", {}).get("matches", [])
    local_hits = sum(aligned(item) for item in local)
    rotation = report.get("rotation", {})
    angles = rotation.get("matches", [])
    rotation_hits = sum(
        name in ANGLES and item["left"] == source and item["right"] == target
        and item["transform"] == "FixedRotation"
        and abs(item["clockwise_degrees"] - math.degrees(ANGLES[name])) <= 3
        and aligned(item) for item in angles)
    hits = 0
    photo = report.get("photometric", {})
    photo_hits = 0
    reverse = report.get("reverse", {})
    reverse_hits = 0
    for item in reverse.get("matches", []):
        if aligned(item):
            reverse_hits += 1
    for item in photo.get("matches", []):
        if aligned(item):
            photo_hits += 1
    for item in report["matches"]:
        if aligned(item):
            hits += 1
    return {"detected": hits + photo_hits + reverse_hits + rotation_hits + local_hits > 0, "aligned_candidates": hits,
            "local_aligned_candidates": local_hits,
            "local_candidates": len(local),
            "rotation_aligned_candidates": rotation_hits,
            "rotation_candidates": len(angles),
            "rotation_degrees": [item["clockwise_degrees"] for item in angles],
            "reverse_aligned_candidates": reverse_hits,
            "reverse_candidates": len(reverse.get("matches", [])),
            "photometric_aligned_candidates": photo_hits,
            "photometric_candidates": len(photo.get("matches", [])),
            "total_candidates": len(report["matches"]),
            "suppressed_lookups": report["suppressed_lookups"],
            "suppressed_rate_groups": report["suppressed_rate_groups"]}


def regressions(rows):
    by_name = {row["variant"]: row["profiles"] for row in rows}
    failures = []
    for profile in PROFILES:
        if not by_name["identity"][profile]["detected"]:
            failures.append("identity / " + profile)
        for name in sorted(NEGATIVES):
            if by_name[name][profile]["negative_pair_flagged"]:
                failures.append(name + " / " + profile)
    for name in LOCAL:
        if not by_name[name]["local"]["local_aligned_candidates"]:
            failures.append(name + " / local")
    if by_name["identity"]["local"]["local_candidates"]:
        failures.append("identity / spurious local mapping")
    for name in ANGLES:
        if not by_name[name]["rotation"]["rotation_aligned_candidates"]:
            failures.append(name + " / rotation")
    for name in ("color_grade", "grayscale", "short_gray"):
        if not by_name[name]["photometric"]["photometric_aligned_candidates"]:
            failures.append(name + " / photometric")
    for name in ("reverse", "short_reverse"):
        if not by_name[name]["reverse"]["reverse_aligned_candidates"]:
            failures.append(name + " / reverse")
    for name in ("crop_pad", "crop_speed_2x", "short_crop_pad", "short_crop_speed"):
        if not by_name[name]["extended"]["aligned_candidates"]:
            failures.append(name + " / extended")
    for name in ("identity", "quarter_turn"):
        if by_name[name]["rotation"]["rotation_candidates"]:
            failures.append(name + " / spurious non-orthogonal fit")
    if not by_name["short_turn"]["dense"]["aligned_candidates"]:
        failures.append("short_turn / dense")
    return failures


# Compare stable ordinary evidence, not release-specific metadata or timings.
ORDINARY_FIELDS = ("schema_version", "visual_evidence_only", "sampling_hz",
                   "paths_may_be_lossy", "videos", "partial_videos",
                   "timeline_recovered", "matches", "review_groups", "issues")


def ordinary_differences(candidate, reference):
    return [key for key in ORDINARY_FIELDS
            if key not in candidate or key not in reference
            or candidate[key] != reference[key]]


def scan_ordinary(exe, dest, sampling, source, target):
    run([exe, "find-excerpts", "--no-progress", "--summary", "--json-report",
         dest, "--sampling", sampling, source, target])
    return json.loads(dest.read_text(encoding="utf-8"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--release-reference", type=Path,
                        help="previous release binary for ordinary evidence parity")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--control-seed", type=int, default=733)
    args = parser.parse_args()
    if args.seed < 0 or args.control_seed < 0 or args.seed == args.control_seed:
        parser.error("use distinct nonnegative source and control seeds")
    if args.output.exists():
        parser.error("output already exists")
    exe = args.uncopy.resolve()
    rows = []
    release_parity = []
    with tempfile.TemporaryDirectory(prefix="uncopy-visual-matrix-") as directory:
        root = Path(directory)
        source = root / "a.mp4"
        encode_source(source, args.seed)
        short = tuple((name, f"trim=start={a}:end={b},setpts=PTS-STARTPTS,{vf}", rate, offset, length)
                      for name, (a, b, vf, rate, offset, length) in SHORT.items())
        negative = root / "negative.mp4"
        encode_source(negative, args.control_seed)
        controls = (("frozen_in_corner", None, 1.0, 0.0, DURATION),
                    ("shared_center", None, 1.0, 0.0, DURATION),
                    ("unrelated_pad", "crop=72:48:12:8,pad=96:64:12:8:black", 1.0, 0.0, DURATION),
                    ("frozen", "trim=end_frame=1,tpad=stop_mode=clone:stop=63", 1.0, 0.0, DURATION),
                    ("unrelated", None, 1.0, 0.0, DURATION))
        local_cases = tuple((name, None, 1.0, -1.5, 5.0) if name.endswith("_inset")
                            else (name, None, 1.0, 0.0, DURATION) for name in LOCAL)
        for name, filters, rate, offset, duration in VARIANTS + short + local_cases + controls:
            # Exercise both index orders for irreversible clipping.
            pair = root / ("0-" + name if name in ("short_steep", "shifted_inset") else name)
            pair.mkdir()
            target = pair / "b.mp4"
            pair_source = source
            if name.endswith("_inset"):
                position = "36:8" if name == "short_inset" else "34:10"
                run(["ffmpeg", "-nostdin", "-v", "error", "-filter_complex_threads", "1",
                     "-i", negative, "-i", source, "-filter_complex",
                     "[1:v]trim=start=1.5:end=6.5,setpts=PTS-STARTPTS,scale=48:32[in];"
                     f"[0:v][in]overlay={position}:shortest=1", "-c:v", "mpeg4", "-q:v", "5", target])
            elif name.endswith("_crops"):
                pair_source = pair / "a.mp4"
                position = "18:12" if name == "two_crops" else "16:10"
                for dest, origin in ((pair_source, "0:0"), (target, position)):
                    run(["ffmpeg", "-nostdin", "-v", "error", "-i", source, "-vf",
                         "crop=72:48:" + origin, "-c:v", "mpeg4", "-q:v", "5", dest])
            elif name == "frozen_in_corner":
                run(["ffmpeg", "-nostdin", "-v", "error", "-filter_complex_threads", "1",
                     "-i", negative, "-i", source, "-filter_complex",
                     "[1:v]trim=end_frame=1,scale=48:32[still];[0:v][still]overlay=48:32",
                     "-c:v", "mpeg4", "-q:v", "5", target])
            elif name == "shared_center":
                # Identical local cues alone must never validate full-frame rotation.
                run(["ffmpeg", "-nostdin", "-v", "error", "-filter_complex_threads", "1",
                     "-i", negative, "-i", source, "-filter_complex",
                     "[1:v]crop=24:16:36:24[patch];[0:v][patch]overlay=36:24",
                     "-c:v", "mpeg4", "-q:v", "5", target])
            elif filters is None:
                target.write_bytes(negative.read_bytes())
            else:
                run(["ffmpeg", "-nostdin", "-v", "error", "-filter_threads", "1",
                     "-i", negative if name == "unrelated_pad" else source, "-vf", filters, "-c:v", "mpeg4", "-q:v", "5", target])
            profiles = {}
            ordinary = None
            for profile, flags in PROFILES.items():
                dest = pair / f"{profile}.json"
                run([exe, "find-excerpts", "--no-progress", "--summary", "--json-report",
                     dest, *flags, pair_source, target])
                report = json.loads(dest.read_text(encoding="utf-8"))
                result = check_pair(report, rate, offset, duration, name)
                if profile == "dense":
                    ordinary = report["matches"]
                    if args.release_reference is not None:
                        reference = scan_ordinary(
                            args.release_reference.resolve(), pair / "release-dense.json",
                            "dense", pair_source, target)
                        release_parity.append({
                            "variant": name, "sampling": "dense",
                            "candidate_version": report["uncopy_version"],
                            "reference_version": reference["uncopy_version"],
                            "different_fields": ordinary_differences(report, reference),
                        })
                elif profile == "photometric":
                    if ordinary != report["matches"]:
                        raise RuntimeError("photometric pass changed ordinary visual evidence")
                    result["ordinary_evidence_equal"] = True
                    photo = report["photometric"]
                    if photo["skipped_budget"]:
                        raise RuntimeError("unexpected generated photometric budget skip")
                    result["photometric_elapsed_seconds"] = photo["elapsed_seconds"]
                    result["photometric_normalized_bytes"] = photo["normalized_bytes"]
                    result["photometric_sampling_hz"] = photo["sampling_hz"]
                    if photo["reduced_cadence"] or photo["sampling_hz"] != 8:
                        raise RuntimeError("unexpected generated photometric cadence reduction")
                elif profile == "local":
                    if ordinary != report["matches"]:
                        raise RuntimeError("local pass changed ordinary visual evidence")
                    local = report["local"]
                    if local["skipped_budget"] or local["sampling_hz"] != 4:
                        raise RuntimeError("unexpected local budget skip or cadence")
                    result["ordinary_evidence_equal"] = True
                    for key in ("elapsed_seconds", "suppressed_fits", "suppressed_votes",
                                "suppressed_lookups"):
                        result["local_" + key] = local[key]
                elif profile == "rotation":
                    if ordinary != report["matches"]:
                        raise RuntimeError("rotation pass changed ordinary visual evidence")
                    rotation = report["rotation"]
                    if rotation["skipped_budget"] or rotation["sampling_hz"] != 4:
                        raise RuntimeError("unexpected rotation budget skip or cadence")
                    result["ordinary_evidence_equal"] = True
                    result["rotation_elapsed_seconds"] = rotation["elapsed_seconds"]
                    result["rotation_suppressed_fits"] = rotation["suppressed_fits"]
                elif profile == "reverse":
                    if ordinary != report["matches"]:
                        raise RuntimeError("reverse pass changed ordinary visual evidence")
                    result["ordinary_evidence_equal"] = True
                    reverse = report["reverse"]
                    if reverse["skipped_queries"]:
                        raise RuntimeError("unexpected generated reverse budget skip")
                    result["reverse_elapsed_seconds"] = reverse["elapsed_seconds"]
                result["scan_elapsed_seconds"] = report["metrics"]["elapsed_seconds"]
                if name in NEGATIVES:
                    result["negative_pair_flagged"] = (result["total_candidates"]
                                                       + result["photometric_candidates"]
                                                       + result["local_candidates"]
                                                       + result["rotation_candidates"]
                                                       + result["reverse_candidates"]) > 0
                    del result["detected"]
                    del result["aligned_candidates"]
                profiles[profile] = result
            if args.release_reference is not None and name in {
                "identity", "resize_reencode", "short_turn", "short_inset",
                "frozen", "unrelated",
            }:
                for sampling in ("adaptive", "micro"):
                    candidate = scan_ordinary(
                        exe, pair / f"candidate-{sampling}.json", sampling, pair_source, target)
                    reference = scan_ordinary(
                        args.release_reference.resolve(), pair / f"release-{sampling}.json",
                        sampling, pair_source, target)
                    release_parity.append({
                        "variant": name, "sampling": sampling,
                        "candidate_version": candidate["uncopy_version"],
                        "reference_version": reference["uncopy_version"],
                        "different_fields": ordinary_differences(candidate, reference),
                    })
            rows.append({"variant": name, "positive": name not in NEGATIVES, "profiles": profiles})
            print(name + ": " + json.dumps(profiles, sort_keys=True), flush=True)
    failures = regressions(rows)
    failures.extend(f"ordinary release parity / {r['variant']} / {r['sampling']}: "
                    f"{r['different_fields']}" for r in release_parity if r["different_fields"])
    for failure in failures:
        print("REGRESSION: " + failure)
    output = {"regressions": failures, "schema_version": 1, "cases": rows,
              "seed": args.seed, "control_seed": args.control_seed,
              "ordinary_release_parity": release_parity,
              "note": "Designed transformations of synthetic footage. A miss does not prove "
                      "a transformation is universally unsupported; a hit does not establish "
                      "general robustness. No natural footage was evaluated."}
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(output, file, indent=2, allow_nan=False)
        file.write("\n")
    return int(bool(failures))


if __name__ == "__main__":
    raise SystemExit(main())
