#!/usr/bin/env python3
"""Generated true-PTS sampling phase positive and negative controls; no user media."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from saturation_replay_controls import frames

FPS = 32
FRAME_BYTES = 64 * 64 * 3

def encode(path, rgb, codec, fps=FPS):
    opts = ["-crf", "18"] if codec == "libx264" else []
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
                    "-video_size", "64x64", "-framerate", str(fps), "-i", "pipe:0",
                    "-an", "-c:v", codec, *opts, "-pix_fmt", "yuv420p", "-threads", "1",
                    "-fps_mode", "passthrough", str(path)], input=rgb, check=True, timeout=60)

def probe(exe, query, target, start=0):
    p = subprocess.run([exe, "probe-phase", query, target, "--target-start", str(start)],
                       check=True, timeout=90, capture_output=True, text=True)
    obj = json.loads(p.stdout)
    assert obj["format"] == "uncopy.phase-probe" and obj["schema_version"] == 1
    return obj

def baseline(exe, root, query, target):
    output = root / (query.stem + ".json")
    subprocess.run([exe, "find-excerpts", "--sampling", "dense", "--jobs", "1", "--no-progress",
                    "--json-report", output, target, query], check=True, timeout=90,
                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    r = json.loads(output.read_text())
    assert r["suppressed_lookups"] == 0 and not r["issues"] and not r["partial_videos"]
    return len(r["matches"])

def run(exe, root):
    rgb = b"".join(frames(73, 40 * FPS))
    neg = b"".join(frames(91, 6 * FPS))
    target = root / "source.mkv"
    encode(target, rgb, "ffv1")
    counts = []
    for codec in ("ffv1", "libx264"):
        for phase in range(4):
            cut = 30 * FPS + phase
            q = root / f"{codec}-{phase}.mkv"
            excerpt = rgb[cut*FRAME_BYTES:(cut+6*FPS)*FRAME_BYTES]
            encode(q, excerpt, codec)
            baseline_n = baseline(exe, root, q, target)
            if phase == 0: assert baseline_n > 0
            if phase == 1: assert baseline_n == 0
            result = probe(exe, q, target)
            assert result["status"] == "supported_samples", result
            hit, = result["sampled_hits"]
            assert abs(hit["offset_seconds"] - cut/FPS) <= .0021, hit
            assert hit["held_out_pairs"] >= 20 and hit["sampled_span_seconds"] >= 4.9, hit
            qn, qd = hit["query_time_base"]
            tn, td = hit["target_time_base"]
            assert len(hit["aligned_pts"]) == hit["held_out_pairs"]
            assert all(qp * qn / qd >= .5 and abs(tp * tn / td - qp * qn / qd - cut/FPS) <= .0021
                       for qp, tp in hit["aligned_pts"])
            counts.append((codec, phase, baseline_n, hit["offset_seconds"], hit["held_out_pairs"]))
    q = root / "libx264-1.mkv"
    assert probe(exe, q, target, 25)["status"] == "supported_samples"
    assert probe(exe, q, target, 35)["status"] == "no_supported_samples"
    for label, data in [("independent", neg),
                        ("shared-anchor", excerpt[:FPS*FRAME_BYTES] + neg[FPS*FRAME_BYTES:]),
                        ("reverse", b"".join(excerpt[i:i+FRAME_BYTES] for i in
                         range(len(excerpt)-FRAME_BYTES, -1, -FRAME_BYTES)))]:
        path = root / (label + ".mkv")
        encode(path, data, "ffv1")
        result = probe(exe, path, target)
        assert not result["sampled_hits"] and result["status"] == "no_supported_samples", result
        if label == "shared-anchor": assert result["checked_hypotheses"] >= 1
    dup = root / "double.mkv"
    encode(dup, excerpt+neg+excerpt, "ffv1")
    repeated = probe(exe, root/"libx264-3.mkv", dup)
    assert repeated["status"] == "ambiguous" and len(repeated["sampled_hits"]) == 2, repeated
    frozen = root / "frozen.mkv"
    encode(frozen, rgb[:FRAME_BYTES] * (6*FPS), "ffv1")
    cap = probe(exe, frozen, frozen)
    assert cap["status"] == "candidate_budget_exhausted" and not cap["sampled_hits"], cap
    oversized = probe(exe, target, target)
    assert oversized["status"] == "outside_profile" and not oversized["sampled_hits"]
    ntsc_source = root / "ntsc-source.mkv"
    ntsc_cut = root / "ntsc-cut.mkv"
    encode(ntsc_source, rgb, "ffv1", "30000/1001")
    n = 901
    encode(ntsc_cut, rgb[n*FRAME_BYTES:(n+180)*FRAME_BYTES], "libx264", "30000/1001")
    ntsc = probe(exe, ntsc_cut, ntsc_source)
    assert ntsc["status"] == "supported_samples" and abs(ntsc["sampled_hits"][0]["offset_seconds"]
                                                            - n*1001/30000) < .0021, ntsc
    print("30000/1001 fractional-rate H.264 cut supported at", ntsc["sampled_hits"][0]["offset_seconds"])
    for row in counts: print("codec=%s phase=%d baseline=%d offset=%.3fs held_out=%d" % row)
    print("Nonzero target seek, search window exclusion, independent seed, shared anchor, reversal,"
          " repeated occurrence, frozen budget and query frame cap controls passed.")

if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("uncopy", type=Path)
    args = ap.parse_args()
    with TemporaryDirectory() as tmp:
        run(str(args.uncopy.resolve()), Path(tmp))
