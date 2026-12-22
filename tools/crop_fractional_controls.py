"""Fractional crop/rate regression with direct timestamp ground truth."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess

from adversarial_media import ffmpeg


PATTERN = "testsrc2=s=320x180:r=24:d=12"
CROP = "crop=240:136:20:32"
COLOR = "hue=H=0.73*t"
CODEC = ("-c:v", "ffv1", "-threads", 1)


def generate(path, *, fast, crop):
    # Generate the same native pictures in both variants, then assign a
    # fresh input clock. Retiming PTS in the source's 1/24 timebase can
    # create duplicate PTS and leave output vsync to drop or repeat pictures.
    width, height = (240, 136) if crop else (320, 180)
    filters = f"{COLOR},{CROP}" if crop else COLOR
    raw = ffmpeg("-f", "lavfi", "-i", PATTERN, "-vf", filters,
                 "-pix_fmt", "yuv420p", "-threads", 1, "-f", "rawvideo", "pipe:1")
    assert len(raw) == 288 * width * height * 3 // 2, "unexpected generator frame count"
    fps = 36 if fast else 24
    subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-n", "-f", "rawvideo",
         "-pixel_format", "yuv420p", "-video_size", f"{width}x{height}",
         "-framerate", str(fps), "-i", "pipe:0", "-fps_mode", "passthrough",
         *map(str, CODEC), str(path)],
        input=raw, check=True, timeout=120,
    )
    probe = subprocess.check_output(
        ["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_frames",
         "-show_entries", "frame=best_effort_timestamp_time", "-of", "json", str(path)],
        timeout=120,
    )
    times = [float(f["best_effort_timestamp_time"]) for f in json.loads(probe)["frames"]]
    assert len(times) == 288, (path, len(times))
    assert all(abs(t - i / fps) <= 0.001 for i, t in enumerate(times)), (path, times)


def scan(binary, media, report, *flags, sampling="dense"):
    subprocess.run(
        [str(binary), "find-excerpts", "--no-progress", "--sampling", sampling,
         *flags, "--json-report", str(report), str(media)],
        check=True, timeout=120, stdout=subprocess.DEVNULL,
    )
    result = json.loads(report.read_bytes())
    assert result["issues"] == [], result["issues"]
    assert len(result["videos"]) == len(list(media.glob("*.mkv"))), result["videos"]
    return result["matches"]


def check_pair(binary, root, *, fast_crop):
    root.mkdir()
    generate(root / "fast.mkv", fast=True, crop=fast_crop)
    generate(root / "slow.mkv", fast=False, crop=not fast_crop)
    matches = scan(binary, root, root / "both.json", "--crop-search", "--rate-search")
    assert len(matches) == 1, matches
    m = matches[0]
    assert (Path(m["left"]).stem, Path(m["right"]).stem) == ("slow", "fast"), m
    assert m["transform"] == "Identity" and m["spatial_match"] == "Crop", m
    assert not m["ambiguous"] and abs(m["rate"] - 2/3) <= 0.02, m
    assert abs(m["offset_seconds"]) <= 0.05, m
    assert all(m[side + "_interval"]["coverage"] >= 0.97 for side in ("left", "right")), m
    assert len(m["aligned_positions"]) >= 30, m
    assert all(abs(slow - 1.5 * fast) <= 0.05
               for slow, fast in m["aligned_positions"]), m


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    binary, root = args.uncopy.resolve(), args.output.resolve()
    root.mkdir()
    fast_full = root / "fast-full"
    check_pair(binary, fast_full, fast_crop=False)
    check_pair(binary, root / "fast-cropped", fast_crop=True)
    assert not scan(binary, fast_full, root / "default.json")
    assert not scan(binary, fast_full, root / "crop.json", "--crop-search")
    assert not scan(binary, fast_full, root / "rate.json", "--rate-search")
    assert not scan(binary, fast_full, root / "standard.json", "--crop-search",
                    "--rate-search", sampling="standard")

    controls = root / "controls"
    controls.mkdir()
    shutil.copyfile(fast_full / "fast.mkv", controls / "fast.mkv")
    ffmpeg("-f", "lavfi", "-i", "smptebars=s=240x136:r=24:d=12",
           *CODEC, controls / "unrelated.mkv")
    # Three seconds of different footage: neither surviving shared span is
    # a full-length compound match.
    ffmpeg("-f", "lavfi", "-i", PATTERN, "-f", "lavfi", "-i",
           "smptebars=s=320x180:r=24:d=12", "-filter_complex",
           f"[0:v]{COLOR}[src];[src][1:v]overlay=enable='gte(t,4)*lt(t,7)',{CROP}",
           *CODEC, controls / "replaced.mkv")
    assert not scan(binary, controls, root / "negative.json", "--crop-search", "--rate-search")
    print("Both fractional crop orientations align; no unrelated or replacement matches")


if __name__ == "__main__":
    main()
