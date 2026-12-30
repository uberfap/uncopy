#!/usr/bin/env python3
"""Independent ordinary forward RGB motion-gate ground truth, no user media."""
import argparse
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import time

from decoder_benchmark import payloads
from evidence import read_json, report_schema, require
from saturation_replay_controls import frames
from saturation_motion_sensitivity import slow_frames, stream_encode, true_cut


def scan(exe, root, label, query, target, sampling="dense", jobs=2):
    out = root / (label + ".json")
    start = time.monotonic()
    subprocess.run([exe, "find-excerpts", "--sampling", sampling, "--jobs", str(jobs), "--no-progress",
                    "--cache-dir", root / "cache", "--json-report", out, query, target],
                   timeout=240, check=True, stdout=subprocess.DEVNULL)
    r = report_schema(read_json(out))
    require(not r["issues"] and not r["partial_videos"] and not r["suppressed_lookups"],
            "ordinary forward control must be complete and unsuppressed")
    return r, time.monotonic() - start


def truth_hits(report, query, target, offset, duration, transform):
    hits = []
    for m in report["matches"]:
        names = [Path(m[s]).resolve() for s in ("left", "right")]
        require(set(names) == {query.resolve(), target.resolve()}, "unexpected pair")
        q = "left" if names[0] == query.resolve() else "right"
        t = "right" if q == "left" else "left"
        actual_offset = m["offset_seconds"] if q == "left" else -m["offset_seconds"]
        expected_transform = transform if q == "left" else {
            "Rotate90Clockwise": "Rotate270Clockwise",
            "Rotate270Clockwise": "Rotate90Clockwise",
            "Identity": "Identity",
            "ReflectHorizontal": "ReflectHorizontal",
        }[transform]
        if (abs(actual_offset - offset) <= .25 and m[q + "_interval"]["coverage"] >= .85
                and m[q + "_interval"]["start_seconds"] <= .25
                and m[q + "_interval"]["end_seconds"] >= duration - .25
                and m["transform"] == expected_transform
                and m[t + "_interval"]["start_seconds"] >= offset - .5
                and m[t + "_interval"]["end_seconds"] <= offset + duration + .5):
            hits.append(m)
    return hits


def near_threshold(exe, reference, root):
    root.mkdir()
    target, negative, positive = (root / f for f in ("z-target.mkv", "a-independent.mkv", "a-true.mkv"))
    stream_encode(target, frames(727, 8200, amplitude=15))
    stream_encode(negative, frames(991, 448, amplitude=15))
    true_cut(target, positive, 5000, 448)
    r0, t0 = scan(reference, root, "negative-old", negative, target)
    before_payloads = payloads(root / "cache")
    r1, t1 = scan(exe, root, "negative-new", negative, target, jobs=1)
    r2, t2 = scan(exe, root, "negative-new-j2", negative, target, jobs=2)
    require(r0["matches"] and not r1["matches"] and not r2["matches"] and
            r1["withheld_fine_motion_runs"] == r2["withheld_fine_motion_runs"] > 0,
            "independent near-threshold negative should be withheld across job counts")
    require(r1["metrics"]["decoder_processes"] == r2["metrics"]["decoder_processes"] == 0
            and payloads(root / "cache") == before_payloads, "motion guard must reuse existing fingerprints")
    for r in (r1, r2):
        require(all(a["offset_candidates"] == b["offset_candidates"] and
                    a["posting_candidates"] == b["posting_candidates"]
                    for a, b in zip(r0["metrics"]["matching"], r["metrics"]["matching"])),
                "ordinary retrieval changed")
    old, _ = scan(reference, root, "positive-old", positive, target)
    new, _ = scan(exe, root, "positive-new", positive, target)
    require(truth_hits(old, positive, target, 625, 56, "Identity")
            and truth_hits(new, positive, target, 625, 56, "Identity")
            and len(new["matches"]) == 1, "genuine low-amplitude excerpt not retained")
    print(f"Independent negative: {len(r0['matches'])} -> 0, "
          f"{r1['withheld_fine_motion_runs']} candidate runs withheld; job parity; "
          f"cold reference {t0:.3f}s, warm candidate j1/j2 {t1:.3f}/{t2:.3f}s")
    print(f"Genuine low-amplitude: {len(old['matches'])} -> {len(new['matches'])}, "
          "true position and complete 56s coverage retained")
    pair_path = root / "pair.json"
    proc = subprocess.run([exe, "analyze-pair", "--visual", "--visual-cache", root / "cache",
                           "--json-report", pair_path, negative, target],
                          timeout=180, check=False, stdout=subprocess.DEVNULL)
    pair = read_json(pair_path)
    require(proc.returncode != 0 and pair["visual"]["status"] == "incomplete"
            and not pair["visual"]["direct_records"]
            and pair["visual"]["evidence"]["withheld_fine_motion_runs"] == r1["withheld_fine_motion_runs"]
            and all(side["visual"]["scope"] == "incomplete" and
                    all(span["status"] == "unconfirmed" for span in side["visual"]["spans"])
                    for side in pair["coverage"].values()),
            "withheld ordinary evidence must remain incomplete in unified pair coverage")


def brightness_negative(exe, reference, root):
    root.mkdir()
    q, t = root / "a-independent.mkv", root / "z-target.mkv"
    def drifting(seed, count):
        tables = {d: bytes(max(0,min(255,i+d)) for i in range(256)) for d in range(-20,21)}
        for i, frame in enumerate(frames(seed, count, amplitude=12)):
            phase = i%32
            d = round(-20+40*(phase/16 if phase<=16 else (32-phase)/16))
            yield frame.translate(tables[d])
    stream_encode(q, drifting(834,160))
    stream_encode(t, drifting(992,2200))
    old,_ = scan(reference,root,"brightness-old",q,t)
    new,_ = scan(exe,root,"brightness-new",q,t)
    require(old["matches"] and not new["matches"] and new["withheld_fine_motion_runs"] > 0
            and new["multiscale_motion_rescues"] == 0,
            "synchronized illumination must not rescue unrelated moving texture")
    print(f"Synchronized brightness negative: {len(old['matches'])} -> 0; "
          f"{new['withheld_fine_motion_runs']} candidate runs withheld; 0 multiscale rescues")



def codec_sweep(exe, reference, root):
    root.mkdir()
    rows = []
    for scene, native, filter_chain in (("fast", 30, "hue=H=0.73*t"),
                                        ("slow", 24, "fps=8,fps=24,hue=H=0.21*t")):
        case = root / scene
        case.mkdir()
        target = case / "a-target.mkv"
        subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-f", "lavfi", "-i",
                        f"testsrc2=s=320x180:r={native}:d=12", "-vf", filter_chain,
                        "-c:v", "ffv1", "-threads", "1", target], timeout=120, check=True)
        for label, crf, suffix, transform, phase in (
            ("native18", 18, "", "Identity", 0), ("native28", 28, "", "Identity", 0),
            ("native38", 38, "", "Identity", 0), ("resize", 23, ",scale=160:90", "Identity", 0),
            ("resample25", 23, ",fps=25", "Identity", 0), ("resample15", 23, ",fps=15", "Identity", 0),
            ("rotate", 23, ",transpose=clock", "Rotate270Clockwise", 0),
            ("mirror", 23, ",hflip", "ReflectHorizontal", 0),
            ("phase1", 18, "", "Identity", 1), ("phase3", 32, "", "Identity", 3),
            ("combined", 28, ",transpose=clock,scale=90:160,fps=25", "Rotate270Clockwise", 1),
        ):
            query = case / ("b-" + label + ".mp4")
            subprocess.run(["ffmpeg", "-v", "error", "-nostdin", "-i", target, "-vf",
                            f"trim=start_frame={3*native+phase}:end_frame={8*native+phase},setpts=PTS-STARTPTS{suffix}",
                            "-c:v", "libx264", "-crf", str(crf), "-pix_fmt", "yuv420p",
                            "-threads", "1", query], timeout=120, check=True)
            for sampling in ("standard", "dense"):
                tag = label + "-" + sampling
                old, _ = scan(reference, case, tag + "-old", query, target, sampling)
                new, _ = scan(exe, case, tag + "-new", query, target, sampling)
                old_true = truth_hits(old, query, target, 3+phase/native, 5, transform)
                new_true = truth_hits(new, query, target, 3+phase/native, 5, transform)
                row = (scene, tag, len(old_true), len(new_true), len(old["matches"]),
                       len(new["matches"]), new["withheld_fine_motion_runs"],
                       old["matches"] == new["matches"],
                       [m["sampling_hz"] for m in old_true],
                       [m["sampling_hz"] for m in new_true])
                rows.append(row)
                print(*row, flush=True)
    lost = [r for r in rows if r[2] and not r[3]]
    require(not lost, f"ordinary guard lost previous genuine codec cases: {lost}")
    print(f"Codec sensitivity: {sum(bool(r[2]) for r in rows)}/{len(rows)} old positives, "
          f"{sum(bool(r[3]) for r in rows)}/{len(rows)} guarded; {len(lost)} lost; "
          f"{sum(r[7] for r in rows)}/{len(rows)} exact record parity")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--reference", type=Path, required=True)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--codec-sweep", action="store_true")
    group.add_argument("--brightness-negative", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="uncopy-ordinary-motion-") as root:
        path = Path(root) / "media"
        mode = codec_sweep if args.codec_sweep else brightness_negative if args.brightness_negative else near_threshold
        mode(args.uncopy.resolve(), args.reference.resolve(), path)


if __name__ == "__main__":
    main()
