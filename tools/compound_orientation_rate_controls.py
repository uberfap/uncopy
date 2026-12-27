"""Direct 1.5x + crop + orientation; no unedited common source is scanned.

Use --baseline to run the same inputs through an unmodified comparison build.
Costs are measured, not speed gates. Controls only exercise generated media.
"""
import argparse
import json
from pathlib import Path
import shutil
import statistics

from crop_fractional_controls import CODEC, ffmpeg, generate, scan


def run(binary, media, dest, flags, sampling="dense"):
    matches = scan(binary, media, dest, *flags, sampling=sampling)
    report = json.loads(dest.read_bytes())
    return matches, report["metrics"]


def check(matches, transform):
    assert len(matches) == 1, [(m["transform"], m["rate"]) for m in matches]
    m = matches[0]
    assert m["transform"] == transform and m["spatial_match"] == "Crop", m
    assert {Path(m[s]).stem for s in ("left", "right")} == {"fast", "slow"}, m
    left_fast = Path(m["left"]).stem == "fast"
    rate = 1.5 if left_fast else 2/3
    assert not m["ambiguous"] and abs(m["rate"] - rate) <= 0.02, m
    assert min(m[s+"_interval"]["coverage"] for s in ("left", "right")) >= 0.97, m
    assert len(m["aligned_positions"]) >= 30, m
    assert all(abs(rate * l - r) <= 0.06 for l, r in m["aligned_positions"]), m


def cost(metrics):
    return [metrics["decoder_processes"], metrics["decoded_samples"],
            next(s["seconds"] for s in metrics["stages"] if s["stage"] == "Crop mixed cadence")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir()
    flags = ["--crop-search", "--rate-search"]
    labels = {"hflip": "ReflectHorizontal", "vflip": "ReflectVertical",
              "transpose=clock": "Rotate90Clockwise"}
    costs = []
    for fast_crop in (False, True):
        raw = root / ("raw" + str(int(fast_crop)))
        raw.mkdir()
        generate(raw / "fast.mkv", fast=True, crop=fast_crop)
        generate(raw / "slow.mkv", fast=False, crop=not fast_crop)
        for flip, transform in labels.items():
            name = flip.replace("transpose=", "") + str(int(fast_crop))
            media = root / name
            media.mkdir()
            shutil.copyfile(raw / "slow.mkv", media / "slow.mkv")
            ffmpeg("-i", raw / "fast.mkv", "-vf", flip, *CODEC, media / "fast.mkv")
            m, metrics = run(args.uncopy, media, root / (name+".json"), flags)
            check(m, transform)
            if args.baseline:
                before, old = run(args.baseline, media, root / (name+"-base.json"), flags)
                assert not before, "baseline unexpectedly recovered " + name
                assert cost(old)[:2] == cost(metrics)[:2], "extra media decode"
                costs.append((cost(old)[2], cost(metrics)[2]))
        # Modern candidate must not replace the identity case already shipped.
        m, _ = run(args.uncopy, raw, root / ("identity"+str(int(fast_crop))+".json"), flags)
        check(m, "Identity")
        if args.baseline:
            old, _ = run(args.baseline, raw, root / ("old-identity"+str(int(fast_crop))+".json"), flags)
            assert m == old, "existing identity evidence changed"
    # Stronger negative than an unrelated clip: same footage and geometry,
    # but a replacement invalidates one side's apparently full-length match.
    media = root / "changed"
    media.mkdir()
    shutil.copyfile(root / "hflip1" / "fast.mkv", media / "fast.mkv")
    ffmpeg("-i", root / "hflip1" / "slow.mkv", "-vf",
           "drawbox=x=0:y=0:w=iw:h=ih:c=blue:t=fill:enable='between(t,4,7)'",
           *CODEC, media / "replaced.mkv")
    ffmpeg("-f", "lavfi", "-i", "smptebars=s=240x136:r=24:d=12", *CODEC, media / "unrelated.mkv")
    m, _ = run(args.uncopy, media, root / "negative.json", flags)
    assert not m, m
    for name, flags_, sampling in [("default", [], "dense"), ("crop", flags[:1], "dense"),
                                   ("rate", flags[1:], "dense"), ("standard", flags, "standard")]:
        m, _ = run(args.uncopy, root / "hflip1", root / (name+".json"), flags_, sampling)
        assert not m, name
    print("6 direct matches; 2 identity controls; no negative or disabled-mode records.")
    if costs:
        print("Baseline > candidate mixed-stage medians (s):",
              *(round(statistics.median(col), 4) for col in zip(*costs)))
        print("Per pair (baseline, candidate):", costs)


if __name__ == "__main__":
    main()
