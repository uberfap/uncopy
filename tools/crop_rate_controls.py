"""Direct crop plus 2x playback regression with an unrelated control."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess

from adversarial_media import ffmpeg, generate


def scan(binary, media, report, *flags):
    subprocess.run(
        [str(binary), "find-excerpts", "--no-progress", "--sampling", "dense",
         *flags, "--json-report", str(report), str(media)],
        check=True, timeout=120, stdout=subprocess.DEVNULL,
    )
    result = json.loads(report.read_bytes())
    assert result["issues"] == [], result["issues"]
    assert len(result["videos"]) == 3, result["videos"]
    return result["matches"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    media = root / "media"
    media.mkdir()
    # C = crop A; F = play A at twice normal speed; Q is unrelated.
    # Do not supply A: the proposed match must be corroborated directly.
    generate(root, "CFQ")
    binary = args.uncopy.resolve()
    assert not scan(binary, media, root / "default.json")
    assert not scan(binary, media, root / "crop.json", "--crop-search")
    assert not scan(binary, media, root / "rate.json", "--rate-search")
    check_match(binary, media, root / "compound.json", ("F", "C"), 2.0)

    # Second crop geometry, native cadence and source appearance. Opposite
    # lexical ordering also exercises inversion of the reported time map.
    holdout = root / "holdout"
    holdout.mkdir()
    shutil.copyfile(media / "Q.mov", holdout / "Q.mov")
    pattern = "testsrc2=s=320x180:r=24:d=12"
    encode = ("-c:v", "ffv1", "-threads", 1)
    ffmpeg("-f", "lavfi", "-i", pattern, "-vf",
           "hue=H=0.73*t,crop=240:136:20:32", *encode, holdout / "Zcrop.mkv")
    ffmpeg("-f", "lavfi", "-i", pattern, "-vf",
           r"hue=H=0.73*t,select=not(mod(n\,2)),setpts=N/24/TB",
           "-r", 24, *encode, holdout / "Afast.mkv")
    check_match(binary, holdout, root / "holdout.json", ("Zcrop", "Afast"), 0.5)
    print("Both crop/2x fixtures matched; no unrelated or wrong-offset records")


def check_match(binary, media, report, paths, rate):
    matches = scan(binary, media, report, "--crop-search", "--rate-search")
    assert len(matches) == 1, matches
    match = matches[0]
    assert (Path(match["left"]).stem, Path(match["right"]).stem) == paths, match
    assert match["transform"] == "Identity" and match["spatial_match"] == "Crop", match
    assert abs(match["rate"] - rate) <= 0.03 and abs(match["offset_seconds"]) <= 0.125, match
    assert all(match[side + "_interval"]["coverage"] >= 0.97 for side in ("left", "right")), match
    assert not match["ambiguous"], match
    assert all(abs(right - rate * left) <= 0.125
               for left, right in match["aligned_positions"]), match


if __name__ == "__main__":
    main()
