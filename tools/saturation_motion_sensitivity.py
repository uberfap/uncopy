#!/usr/bin/env python3
"""Replay-only motion-gate sensitivity: true low/slow motion, static, crop."""
import argparse
from pathlib import Path
import random
import subprocess
from tempfile import TemporaryDirectory

from evidence import read_json, report_schema, require
from saturation_replay_controls import encode, frames
from saturation_exact_anchor_controls import reencode


def stream_encode(path, images):
    raw = path.with_suffix(".rgb")
    try:
        with raw.open("wb") as stream:
            for image in images:
                stream.write(image)
        with raw.open("rb") as stream:
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
                            "-video_size", "64x64", "-framerate", "8", "-i", "pipe:0",
                            "-an", "-c:v", "ffv1", "-pix_fmt", "bgr0", "-threads", "1", path],
                           stdin=stream, timeout=180, check=True)
    finally:
        raw.unlink(missing_ok=True)


def slow_frames(seed, count):
    # One swap of opposite-valued pixels per cell per frame. Coarse sums
    # never change, but adjacent mean change is only 3.75 RGB units.
    rng = random.Random(seed)
    cells = [rng.sample([0] * 8 + [1] * 8, 16) for _ in range(16)]
    for _ in range(count):
        grid = bytearray(256)
        for cell, values in enumerate(cells):
            p = rng.choice([j for j, v in enumerate(values) if not v])
            q = rng.choice([j for j, v in enumerate(values) if v])
            values[p], values[q] = values[q], values[p]
            x, y = 4 * (cell % 4), 4 * (cell // 4)
            shade = 70 + 7 * cell
            for row in range(4):
                first = 16 * (y + row) + x
                grid[first:first + 4] = bytes(shade + 15 if v else shade - 15 for v in values[row * 4:row * 4 + 4])
        rows = [b"".join(bytes((gray,)) * 12 for gray in grid[j:j + 16]) for j in range(0, 256, 16)]
        yield b"".join(row * 4 for row in rows)


def scan(exe, root, label, files, *flags):
    out = root / (label + ".json")
    subprocess.run([exe, "find-excerpts", "--sampling", "dense", "--jobs", "2", "--no-progress",
                    "--cache-dir", root / "cache", "--json-report", out, "--saturation-replay",
                    *flags, *files], timeout=180, check=True, stdout=subprocess.DEVNULL)
    r = report_schema(read_json(out))
    require(not r["issues"] and not r["partial_videos"], "incomplete sensitivity fixture")
    return r


def true_cut(source, dest, first, count):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-i", source,
                    "-vf", f"trim=start_frame={first}:end_frame={first+count},setpts=PTS-STARTPTS",
                    "-an", "-c:v", "ffv1", "-pix_fmt", "bgr0", "-threads", "1", dest],
                   check=True, timeout=120)


def compare(exe, reference, root, a, b, label, expected):
    old = scan(reference, root, label + "-old", [a, b])
    new = scan(exe, root, label + "-new", [a, b])
    require(old["suppressed_lookups"] == new["suppressed_lookups"] > 0
            and new["saturation_replay"]["unresolved"],
            "saturated sensitivity must remain explicitly unresolved")
    if expected is None:
        require(not old["matches"] and not new["matches"],
                "static footage must remain insufficient temporal evidence")
    else:
        def planted(m):
            return abs(m["offset_seconds"] - expected) <= .125 and m["left_interval"]["coverage"] > .95
        require(any(planted(m) for m in old["matches"]) and len(new["matches"]) == 1
                and planted(new["matches"][0]) and new["matches"][0]["mean_rgb_error"] == 0
                and new["saturation_replay"]["rejected_fine_motion_runs"] > 0,
                "genuine slow/low motion must be retained while unrelated alternatives are withheld")
    print(f"{label}: old {len(old['matches'])}, new {len(new['matches'])}, "
          f"{new['saturation_replay']['rejected_fine_motion_runs']} runs withheld; unresolved")


def motion(exe, reference, root):
    a, b = root / "a-low.mkv", root / "b-low.mkv"
    stream_encode(a, frames(727, 8200, amplitude=15))
    true_cut(a, b, 5000, 448)
    compare(exe, reference, root, a, b, "genuine low-amplitude", 625)
    f = next(frames(829, 1, amplitude=15))
    a, b = root / "a-static.mkv", root / "b-static.mkv"
    encode(a, f * 2100)
    encode(b, f * 40)
    compare(exe, reference, root, a, b, "static", None)
    a, b = root / "a-slow.mkv", root / "b-slow.mkv"
    stream_encode(a, slow_frames(442, 2800))
    true_cut(a, b, 2200, 64)
    compare(exe, reference, root, a, b, "genuine slow", 275)


def crop(exe, reference, root):
    from adversarial_media import generate
    (root / "media").mkdir()
    generate(root, "CMQ")
    a, c = root / "media/M.mov", root / "media/Q.mov"
    b = root / "C-reencoded.mp4"
    reencode(root / "media/C.mov", b)
    old = scan(reference, root, "crop-old", [b, a, c], "--crop-search")
    new = scan(exe, root, "crop-new", [b, a, c], "--crop-search")
    require(old["matches"] == new["matches"] and old["suppressed_lookups"] == new["suppressed_lookups"]
            and len(new["matches"]) == 1, "independent crop evidence changed")
    m = new["matches"][0]
    require({Path(m["left"]).name, Path(m["right"]).name} == {a.name, b.name}
            and m["spatial_match"] == "Crop" and m["transform"] == "ReflectHorizontal"
            and all(m[side + "_interval"]["coverage"] > .95 for side in ("left", "right"))
            and new["saturation_replay"]["attempted_pairs"] == 0,
            "crop/re-encode must remain direct matching, not full-frame replay")
    print("Crop/mirror plus real H.264 CRF18: one identical direct full-coverage crop record, no negative")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--crop", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="uncopy-motion-sensitivity-") as root:
        (crop if args.crop else motion)(args.uncopy.resolve(), args.reference.resolve(), Path(root))


if __name__ == "__main__":
    main()
