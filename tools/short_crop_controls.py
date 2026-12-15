"""Generated five-second crop localization and competing offset controls (#106)."""
import argparse
import json
from pathlib import Path
import random
import subprocess
import tempfile

from decoder_fixtures import encode

SMALL = "crop=1152:648:64:36,scale=640:360"
INSET = dict(x=3, y=3, width=58, height=58)


def seeded(root, name, seed, repeat=False):
    rng = random.Random(seed)
    shots = []
    for _ in range(240):
        cells = [bytes(rng.randrange(16, 240) for _ in range(3)) for _ in range(48)]
        image = b"".join(cells[y // 8 * 8 + x // 8] for y in range(48) for x in range(64))
        shots.append(image * 3)
    if repeat:
        shots[24:64] = shots[144:184]
    raw = root / (name + ".rgb")
    raw.write_bytes(b"".join(shots))
    return encode(root / (name + ".mp4"), "-f", "rawvideo", "-pixel_format", "rgb24",
                  "-video_size", "64x48", "-framerate", 24, "-i", raw,
                  "-vf", "scale=1280:720:flags=bilinear,setsar=1", "-pix_fmt", "yuv420p",
                  "-c:v", "libx264", "-threads", 3, "-preset", "veryfast",
                  "-g", 90, "-sc_threshold", 0)


def excerpt(root, name, source, filters, start=18):
    return encode(root / (name + ".mp4"), "-threads", 2, "-i", source,
                  "-ss", start, "-t", 5, "-vf", filters, "-c:v", "libx264",
                  "-preset", "veryfast", "-threads", 2)


def cases(root):
    pattern = encode(root / "z-pattern.mp4", "-f", "lavfi", "-i",
                     "testsrc2=s=1280x720:r=30:d=30", "-c:v", "libx264",
                     "-preset", "veryfast", "-threads", 3, "-g", 90, "-sc_threshold", 0)
    query = excerpt(root, "pattern-query", pattern, SMALL)
    yield "periodic", [pattern, query], [18]
    # The first twelve seconds contain a strong lookalike at 6 s, but
    # cannot contain the interval at 18 s from which the query was made.
    early = encode(root / "z-early.mp4", "-i", pattern, "-t", 12, "-map", "0:v:0", "-c", "copy")
    yield "lookalike", [early, query], []
    source = seeded(root, "z-source", 572)
    other = seeded(root, "unrelated", 987)
    for name, filters in [("five", SMALL), ("near", "crop=1160:652,scale=640:360"),
                          ("turn", SMALL + ",transpose=clock"), ("full", "scale=640:360"),
                          ("large", "crop=960:540,scale=640:360")]:
        yield name, [source, excerpt(root, name, source, filters), other], [18]
    # Halfway between two ordinary 4 Hz slots. Require the exact 8 Hz
    # position so either neighbouring quarter-second fails the control.
    odd = excerpt(root, "half-step", source, SMALL, start=14.125)
    yield "half-step", [source, odd, other], [14.125]
    repeated = seeded(root, "z-repeat", 572, repeat=True)
    yield "repeated", [repeated, excerpt(root, "twice", repeated, SMALL)], [3, 18]


def scan(exe, output, files):
    command = [exe, "find-excerpts", "--sampling", "dense", "--crop-search",
               "--no-progress", "--json-report", output, *files]
    subprocess.run(command, timeout=180, check=True, stdout=subprocess.DEVNULL)
    report = json.loads(output.read_bytes())
    if (report["issues"] or report["partial_videos"] or report["timeline_recovered"]
            or report["decoder"]["software_fallbacks"] or len(report["videos"]) != len(files)
            or report["metrics"]["decoder_processes"] != len(files)):
        raise ValueError("incomplete or repeated fixture decode")
    return report


def check(name, files, starts, report):
    matches = sorted(report["matches"], key=lambda m: m["left_interval"]["start_seconds"])
    if len(matches) != len(starts):
        raise ValueError(f"{name}: expected {len(starts)} alignments, got {len(matches)}")
    tolerance = 0.001 if name == "half-step" else 0.125
    for start, match in zip(starts, matches):
        left, right = match["left_interval"], match["right_interval"]
        if ([Path(match[k]).name for k in ("left", "right")] != [f.name for f in files[:2]]
                or abs(left["start_seconds"] - start) > tolerance
                or abs(left["end_seconds"] - start - 5) > tolerance
                or right["coverage"] < 0.95
                or abs(match["offset_seconds"] + start) > tolerance
                or match["transform"] != ("Rotate90Clockwise" if name == "turn" else "Identity")
                or match["spatial_match"] != ("FullFrame" if name == "full" else "Crop")
                or name not in ("full", "large") and match["left_region"] != INSET):
            raise ValueError(f"{name}: unexpected localization, geometry or orientation")


def metrics(report):
    stages = report["metrics"]["stages"]
    return dict(records=len(report["matches"]), suppressed=report["suppressed_lookups"],
                decoders=report["metrics"]["decoder_processes"],
                samples=report["metrics"]["decoded_samples"],
                crop_seconds=sum(s["seconds"] for s in stages if s["stage"].startswith("Crop ")))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--reference", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="uncopy-short-crop-") as work:
        root = Path(work)
        for i, (name, files, starts) in enumerate(cases(root)):
            runs = [("candidate", args.uncopy)]
            if args.reference:
                runs.append(("reference", args.reference))
            reports = {role: scan(exe.resolve(strict=True), root / f"{name}-{role}.json", files)
                       for role, exe in (reversed(runs) if i % 2 else runs)}
            check(name, files, starts, reports["candidate"])
            if args.reference:
                old, new = reports["reference"], reports["candidate"]
                if old["matches"] and old["matches"] != new["matches"]:
                    raise ValueError(f"{name}: changed existing evidence")
                if metrics(old)["samples"] != metrics(new)["samples"]:
                    raise ValueError(f"{name}: sample counts differ")
            print(json.dumps(dict(case=name, **{k: metrics(v) for k, v in reports.items()})),
                  flush=True)


if __name__ == "__main__":
    main()
