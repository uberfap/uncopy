#!/usr/bin/env python3
"""Measure visual transformation coverage on deterministic generated footage."""
import argparse
import json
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
PROFILES = {
    "dense": ["--sampling", "dense"],
    "photometric": ["--sampling", "dense", "--photometric-search"],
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


def check_pair(report, rate, offset, duration):
    if (report.get("schema_version") != 1
            or report.get("visual_evidence_only") is not True):
        raise ValueError("unexpected visual schema")
    if report["issues"] or report["partial_videos"] or len(report["videos"]) != 2:
        raise RuntimeError("generated visual pair not fully decoded")
    paths = {Path(v["path"]).name: v["path"] for v in report["videos"]}
    source, target = paths["a.mp4"], paths["b.mp4"]
    _, truth = alignment(source, target, (0.0, DURATION), (0.0, duration), rate, offset)
    hits = 0
    photo = report.get("photometric", {})
    photo_hits = 0
    reverse = report.get("reverse", {})
    reverse_hits = 0
    for item in reverse.get("matches", []):
        key, (candidate, _) = predicted(item)
        if key == tuple(sorted((source, target))) and compatible(candidate, truth, 0.5, 0.5):
            reverse_hits += 1
    for item in photo.get("matches", []):
        key, (candidate, _) = predicted(item)
        if key == tuple(sorted((source, target))) and compatible(candidate, truth, 0.5, 0.5):
            photo_hits += 1
    for item in report["matches"]:
        key, (candidate, _) = predicted(item)
        if key == tuple(sorted((source, target))) and compatible(candidate, truth, 0.5, 0.5):
            hits += 1
    return {"detected": hits + photo_hits + reverse_hits > 0, "aligned_candidates": hits,
            "reverse_aligned_candidates": reverse_hits,
            "reverse_candidates": len(reverse.get("matches", [])),
            "photometric_aligned_candidates": photo_hits,
            "photometric_candidates": len(photo.get("matches", [])),
            "total_candidates": len(report["matches"]),
            "suppressed_lookups": report["suppressed_lookups"],
            "suppressed_rate_groups": report["suppressed_rate_groups"]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("output already exists")
    exe = args.uncopy.resolve()
    rows = []
    with tempfile.TemporaryDirectory(prefix="uncopy-visual-matrix-") as directory:
        root = Path(directory)
        source = root / "a.mp4"
        encode_source(source, 42)
        for name, filters, rate, offset, duration in VARIANTS + (
                ("unrelated", None, 1.0, 0.0, DURATION),):
            pair = root / name
            pair.mkdir()
            target = pair / "b.mp4"
            if filters is None:
                encode_source(target, 733)
            else:
                run(["ffmpeg", "-nostdin", "-v", "error", "-filter_threads", "1",
                     "-i", source, "-vf", filters, "-c:v", "mpeg4", "-q:v", "5", target])
            profiles = {}
            ordinary = None
            for profile, flags in PROFILES.items():
                dest = pair / f"{profile}.json"
                run([exe, "find-excerpts", "--no-progress", "--summary", "--json-report",
                     dest, *flags, source, target])
                report = json.loads(dest.read_text(encoding="utf-8"))
                result = check_pair(report, rate, offset, duration)
                if profile == "dense":
                    ordinary = report["matches"]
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
                    if photo["reduced_cadence"]:
                        raise RuntimeError("unexpected generated photometric cadence reduction")
                elif profile == "reverse":
                    if ordinary != report["matches"]:
                        raise RuntimeError("reverse pass changed ordinary visual evidence")
                    result["ordinary_evidence_equal"] = True
                    reverse = report["reverse"]
                    if reverse["skipped_queries"]:
                        raise RuntimeError("unexpected generated reverse budget skip")
                    result["reverse_elapsed_seconds"] = reverse["elapsed_seconds"]
                result["scan_elapsed_seconds"] = report["metrics"]["elapsed_seconds"]
                if filters is None:
                    result["negative_pair_flagged"] = (result["total_candidates"]
                                                       + result["photometric_candidates"]
                                                       + result["reverse_candidates"]) > 0
                    del result["detected"]
                    del result["aligned_candidates"]
                profiles[profile] = result
            rows.append({"variant": name, "positive": filters is not None, "profiles": profiles})
            print(name + ": " + json.dumps(profiles, sort_keys=True), flush=True)
    output = {"schema_version": 1, "cases": rows,
              "note": "Designed transformations of synthetic footage. A miss does not prove "
                      "a transformation is universally unsupported; a hit does not establish "
                      "general robustness. No natural footage was evaluated."}
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(output, file, indent=2, allow_nan=False)
        file.write("\n")
    # Gate basic identity, the independent negative and validated photometric
    # cases. Other transformations remain observational.
    identity, negative = rows[0], rows[-1]
    by_name = {row["variant"]: row for row in rows}
    # These two photometric positives passed the preceding full CI matrix.
    photometric_regression = any(
        not by_name[name]["profiles"]["photometric"]["photometric_aligned_candidates"]
        for name in ("color_grade", "grayscale"))
    return int(any(not row["detected"] for row in identity["profiles"].values())
               or any(row["negative_pair_flagged"] for row in negative["profiles"].values())
               or photometric_regression)


if __name__ == "__main__":
    raise SystemExit(main())
