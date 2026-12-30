"""Reconstructed adversarial matrix, independent of the original Windows run.

python3 tools/adversarial_media.py --output run --uncopy target/release/uncopy
Use --generate-only for media verification or --smoke for four CI comparisons.
Requires FFmpeg. Use a fresh output directory. Reports measure direct pair
evidence only, never the union of separate library searches. No cleanup actions.
"""
import argparse
from collections import Counter
import hashlib
from itertools import combinations
import json
import math
import random
import struct
from pathlib import Path
import subprocess
import time

from adversarial_segments import SEGMENTS, compare_segments
from validate_pair_report import load, validate

IDS = "ABCDFHJLMNPQRSTW"
MODES = ("visual", "acoustic")
SMOKE = ("AD", "AN", "AT", "AQ")
FILTERS = {
    "B": "pad=384:256:32:38",
    "C": "crop=240:140:60:10",
    "M": "hflip",
    "S": "scale=160:90",
    "W": "drawbox=x=30:y=12:w=64:h=24:color=white@0.8:t=fill",
}
FRAME = 320 * 180 * 3 // 2
SAMPLES = 48000 // 20


def ffmpeg(*args):
    return subprocess.check_output(
        ["ffmpeg", "-nostdin", "-v", "error", "-n", *map(str, args)], timeout=120
    )


def save(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def truth(pair, mode):
    # All source-derived cuts overlap, including H and L over [6, 9).
    unrelated = "QT" if mode == "visual" else "QD"
    return not set(pair).intersection(unrelated)


def soundtrack(seed):
    rng = random.Random(seed)
    pcm = bytearray()
    for _ in range(64):
        low, mid, high = (rng.randrange(a, b) for a, b in
                          ((180, 550), (700, 1250), (1500, 2800)))
        for i in range(12000):
            t = math.tau * i / 48000
            value = (7000 * math.sin(low*t) + 4600 * math.sin(mid*t)
                     + 2600 * math.sin(high*t))
            pcm.extend(struct.pack("<h", int(value)))
    return bytes(pcm)


def generate(root, ids):
    # Independent sources. Each frame has exactly 2,400 mono samples.
    sources = {}
    for key, pattern, seed in zip("AXY", ("testsrc2", "testsrc", "smptebars"),
                                  (210, 510, 990)):
        video = ffmpeg("-f", "lavfi", "-i", f"{pattern}=s=320x180:r=20:d=16",
                       "-vf", "hue=H=0.31*t", "-pix_fmt", "yuv420p", "-threads", 1,
                       "-f", "rawvideo", "-")
        audio = soundtrack(seed)
        if len(video) != 320 * FRAME or len(audio) != 320 * SAMPLES * 2:
            raise ValueError("unexpected generator length")
        sources[key] = (video, audio)

    # Fourth source for the insertion so it shares nothing with Q, D or T.
    insert = (ffmpeg("-f", "lavfi", "-i", "mandelbrot=s=320x180:r=20",
                     "-frames:v", 40, "-pix_fmt", "yuv420p", "-threads", 1,
                     "-f", "rawvideo", "-"),
              ffmpeg("-f", "lavfi", "-i", "sine=f=3600:r=48000:d=2", "-f", "s16le", "-"))
    manifest = {}
    for key in ids:
        video = sources["X" if key == "T" else "Y" if key == "Q" else "A"][0]
        audio = sources["X" if key == "D" else "Y" if key == "Q" else "A"][1]
        if key == "N":
            video = video[:140*FRAME] + insert[0] + video[180*FRAME:]
            audio = audio[:14*48000] + insert[1] + audio[18*48000:]
        elif key == "J":
            def reorder(data):
                size = len(data) // 4
                return b"".join(data[i*size:(i+1)*size] for i in (2, 0, 3, 1))
            video, audio = reorder(video), reorder(audio)
        elif key in "LH":
            start = 1 if key == "L" else 6
            video = video[start*20*FRAME:(start+8)*20*FRAME]
            audio = audio[start*96000:(start+8)*96000]
        elif key == "F":
            video = b"".join(video[i:i+FRAME] for i in range(0, len(video), FRAME*2))
            audio = bytes(b for i, b in enumerate(audio) if i % 4 < 2)
        elif key == "R":
            video = b"".join(video[i:i+FRAME] for i in reversed(range(0, len(video), FRAME)))
            audio = b"".join(audio[i:i+2] for i in reversed(range(0, len(audio), 2)))

        raw, pcm = root / "input.yuv", root / "input.pcm"
        raw.write_bytes(video)
        pcm.write_bytes(audio)
        options = ["-vf", FILTERS.get(key, "null")]
        if key == "P":
            options = ["-filter_complex", "color=navy:s=320x180:r=20:d=16[bg];"
                       "[0:v]scale=160:90[fg];[bg][fg]overlay=120:60:shortest=1[out]",
                       "-map", "[out]", "-map", "1:a"]
        path = root / "media" / (key + ".mov")
        ffmpeg("-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", "320x180", "-r", 20,
               "-i", raw, "-f", "s16le", "-ar", 48000, "-ac", 1, "-i", pcm,
               *options, "-pix_fmt", "yuv420p", "-c:v", "libx264", "-qp", "0", "-preset", "ultrafast", "-c:a", "pcm_s16le", path)
        raw.unlink()
        pcm.unlink()
        frames = ffmpeg("-i", path, "-map", "0:v", "-f", "rawvideo", "-")
        samples = ffmpeg("-i", path, "-map", "0:a", "-f", "s16le", "-")
        expected = 160 if key in "FLH" else 320
        size = {"B": 384*256, "C": 240*140, "S": 160*90}.get(key, 320*180)
        if (len(frames) != expected * size * 3 // 2 or samples != audio
                or len(samples) != expected * SAMPLES * 2
                or (key not in FILTERS and key != "P" and frames != video)):
            raise ValueError(f"decoded verification failed for {key}")
        manifest[key] = hashlib.sha256(path.read_bytes()).hexdigest()
    if len(set(manifest.values())) != len(ids):
        raise ValueError("unexpected exact duplicate")
    save(root / "checksums.json", manifest)



def visual_motion_limits(report, left, right):
    """Recognize only the new ordinary motion-withholding diagnostic.

    A generated fixture may report valid positive records even when some
    candidate runs were withheld. Do not equate that with exhaustive evidence,
    forgive source/decode failures, or accept other budget-limited searches.
    """
    section = report["visual"]
    evidence = section["evidence"]
    expected = {Path(p).resolve() for p in (left, right)}
    count = evidence.get("withheld_fine_motion_runs")
    if (section["status"] != "incomplete" or type(count) is not int or count <= 0
            or evidence.get("issues") != [] or evidence.get("partial_videos") != []
            or evidence.get("timeline_recovered") != []
            or evidence.get("paths_may_be_lossy") is not False
            or any(type(evidence.get(k)) is not int or evidence[k] != 0
                   for k in ("suppressed_lookups", "suppressed_rate_groups"))
            or any(type(evidence.get(k, 0)) is not int or evidence.get(k, 0) != 0
                   for k in ("withheld_crop_motion_runs", "withheld_crop_boundary_runs"))
            or "crop_adaptive" in evidence or "saturation_replay" in evidence):
        return {}
    videos = evidence.get("videos")
    if not isinstance(videos, list) or len(videos) != 2:
        return {}
    durations = {Path(v["path"]).resolve(): v["duration_seconds"] for v in videos}
    if set(durations) != expected or any(
            type(d) not in (int, float) or not math.isfinite(d) or d <= 0
            for d in durations.values()):
        return {}
    for side, source in (("left", left), ("right", right)):
        path = Path(source).resolve()
        coverage = report["coverage"][side]["visual"]
        if (Path(report[side]["path"]).resolve() != path
                or coverage["scope"] != "incomplete"
                or coverage["duration_seconds"] != durations[path]):
            return {}
    return {"withheld_fine_motion_runs": count}

def score(report, pair, root):
    validate(report)
    if any(report[k]["status"] != "reported_profile" for k in ("exact", "decoded_audio_tracks")):
        raise ValueError(f"{pair}: incomplete byte or audio track check")
    for side, key in zip(("left", "right"), pair):
        if Path(report[side]["path"]).resolve() != root / "media" / (key + ".mov"):
            raise ValueError(f"{pair}: wrong input")
    row = {}
    for mode in MODES:
        section = report[mode]
        if section["status"] == "not_requested" or (
                mode == "visual" and section["status"] == "scope_unknown"):
            raise ValueError(f"{pair}: missing or incomplete {mode}")
        if mode == "visual" and section["status"] == "reported_profile":
            withheld = section["evidence"].get("withheld_fine_motion_runs", 0)
            if type(withheld) is not int or withheld != 0:
                raise ValueError(f"{pair}: motion withheld without incomplete visual scope")
        found = bool(section["direct_records"])
        label = ("T" if found == truth(pair, mode) else "F") + ("P" if found else "N")
        row[mode] = {"classification": label, "scope": section["status"]}
        if section["status"] == "incomplete":
            evidence = section["evidence"]
            if mode == "visual":
                limits = visual_motion_limits(report, *(root / "media" / (key + ".mov")
                                                         for key in pair))
            else:
                limits = {k: evidence[k] for k in ("suppressed_lookups", "suppressed_offsets",
                                                   "suppressed_hypotheses")
                          if type(evidence.get(k)) is int and evidence[k] > 0}
                if evidence.get("issues") != [] or evidence.get("decoded_files") != 2:
                    limits = {}
            if not limits:
                raise ValueError(f"{pair}: unexplained incomplete {mode} scan")
            row[mode]["limits"] = limits
            if not found:
                row[mode]["classification"] = "unresolved"
        if pair in SEGMENTS:
            row[mode]["segment_truth"] = compare_segments(pair, mode, section)
        if pair == "AN":
            # Never assume a missing span on an unknown timeline means a gap.
            for side in ("left", "right"):
                spans = report["coverage"][side][mode]["spans"]
                seconds = Counter()
                for span in spans:
                    seconds[span["status"]] += max(
                        0, min(9, span["end_seconds"]) - max(7, span["start_seconds"]))
                row[mode][side + "_replacement_seconds"] = dict(seconds)
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--smoke", action="store_true")
    selection.add_argument("--segment-controls", action="store_true")
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--generate-only", action="store_true")
    group.add_argument("--uncopy", type=Path)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True)
    (root / "media").mkdir()
    if args.smoke:
        pairs = SMOKE
    elif args.segment_controls:
        pairs = tuple(SEGMENTS)
    else:
        pairs = ["".join(p) for p in combinations(IDS, 2)]
    expected = {p: {m: truth(p, m) for m in MODES} for p in pairs}
    save(root / "expected.json", expected)
    save(root / "plan.json", {
        "A": "original", "D": "alternate audio", "T": "alternate picture",
        "Q": "independent control", "N": "replace both streams over [7,9)",
        "J": "four-second blocks 2,0,3,1", "F": "2x with pitch change",
        "R": "reverse both streams", "H": "[6,14)", "L": "[1,9)",
        "P": "half-size inset at (120,60) on navy", **FILTERS,
    })
    generate(root, sorted(set("".join(pairs))))
    if args.generate_only:
        return

    rows = {}
    for pair in pairs:
        path = root / (pair + ".json")
        start = time.monotonic()
        result = subprocess.run([str(args.uncopy.resolve()), "analyze-pair",
                        *(str(root / "media" / (key + ".mov")) for key in pair),
                        "--visual", "--audio", "--audio-tracks", "1", "--json-report", str(path)],
                       check=False, timeout=300)
        elapsed = time.monotonic() - start
        rows[pair] = score(load(path), pair, root)
        # The checked, explicitly limited search can still yield valid positive
        # records. Accept only the documented incomplete exit, never as absence.
        if result.returncode and not (
                result.returncode == 1 and any("limits" in rows[pair][m] for m in MODES)):
            result.check_returncode()
        rows[pair]["exit_code"] = result.returncode
        print(pair, rows[pair], flush=True)
        rows[pair]["seconds"] = elapsed
        save(root / "pairs.json", rows)
    totals = {m: Counter(row[m]["classification"] for row in rows.values()) for m in MODES}
    save(root / "totals.json", totals)
    print(totals)
    check_classifications(rows)


def check_classifications(rows):
    if any(row[m]["classification"] == "FP" for row in rows.values() for m in MODES):
        raise SystemExit("Unexpected cross-source evidence. Inspect pairs.json.")
    if any(truth(p, m) and rows[p][m]["classification"] != "TP" for p in SMOKE if p in rows for m in MODES):
        raise SystemExit("Missing direct control match. Inspect pairs.json.")


if __name__ == "__main__":
    main()
