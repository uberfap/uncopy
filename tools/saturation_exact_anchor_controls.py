#!/usr/bin/env python3
"""Generated true intervals beyond coarse-band replay budgets, at two cadences."""
import argparse
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time

from decoder_benchmark import payloads
from evidence import require
from saturation_long_edit_controls import scan
from saturation_replay_controls import encode, frames, rotate_clockwise, verified_content

STRIDE = 64 * 64 * 3


def reencode(src, dst):
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(src), "-an",
                    "-c:v", "libx264", "-crf", "18", "-pix_fmt", "yuv420p",
                    "-threads", "1", str(dst)], timeout=120, check=True)


def fixture(root, hz, mode):
    root.mkdir()
    n, seg, gap = (8200, 176, 96) if hz == 8 else (34000, 176, 96)
    high, low = (6010, 71) if hz == 8 else (5011, 199)
    seed = 226 if hz == 8 else 555
    if mode == "short":
        n, seg, gap, high, low, seed = 17000, 22, 20, 16376, 91, 775
    a, b, c, z = (root / f for f in ("a-target.mkv", "b-edit.mkv", "c-negative.mkv", "z-target.mkv"))
    first, second = [], []
    repeated = 16340 if hz == 4 else None
    # Stage raw frames on disk (maximum about 400 MiB) with bounded
    # memory, then encode with an actual subprocess timeout.
    raw = root / "source.rgb"
    try:
        with raw.open("wb") as stream:
            for i, frame in enumerate(frames(seed, n)):
                if high <= i < high + seg:
                    first.append(frame)
                if low <= i < low + seg:
                    second.append(frame)
                if repeated is not None and repeated <= i < repeated + seg:
                    frame = first[i - repeated]
                stream.write(frame)
        with raw.open("rb") as stream:
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
                            "-video_size", "64x64", "-framerate", str(hz), "-i", "pipe:0",
                            "-an", "-c:v", "ffv1", "-pix_fmt", "bgr0", "-threads", "1", str(a)],
                           stdin=stream, timeout=180, check=True)
    finally:
        raw.unlink(missing_ok=True)
    require(len(first) == len(second) == seg, "incomplete planted source intervals")
    placements = [(0, high, seg, "Rotate270Clockwise")]
    if repeated is not None:
        placements.append((0, repeated, seg, "Rotate270Clockwise"))
    placements.append((seg + gap, low, seg, "Identity"))
    shutil.copyfile(a, z)
    second_bytes = b"".join(second)
    if mode == "mixed":
        original_segment, compressed_segment = root / "segment.mkv", root / "segment-encoded.mp4"
        encode(original_segment, second_bytes, hz)
        reencode(original_segment, compressed_segment)
        second_bytes = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", str(compressed_segment),
                                       "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"],
                                      capture_output=True, timeout=60, check=True).stdout
        require(len(second_bytes) == seg * STRIDE and second_bytes != b"".join(second),
                "mixed fixture must have distinct decoded re-encoded frames")
    edit_raw = rotate_clockwise(b"".join(first)) + b"".join(frames(194 if mode == "short" else 993, gap)) + second_bytes
    q = 2 * seg + gap
    negative_raw = b"".join(frames(311 if mode == "short" else 883, q))
    if mode == "lossy":
        for path, raw_bytes in ((b, edit_raw), (c, negative_raw)):
            lossless = path.with_suffix(".source.mkv")
            encode(lossless, raw_bytes, hz)
            reencode(lossless, path)
    else:
        encode(b, edit_raw, hz)
        encode(c, negative_raw, hz)
    return n + 2 * q, placements, [a, b, c], [b, c, z]


def check(report, placements, hz, mode):
    normal = []
    for m in report["matches"]:
        names = [Path(m[s]).name for s in ("left", "right")]
        require(set(names) in ({"a-target.mkv", "b-edit.mkv"}, {"z-target.mkv", "b-edit.mkv"}),
                "negative or unrelated pair produced evidence")
        if names[0] != "b-edit.mkv":
            m = dict(m, left_interval=m["right_interval"], right_interval=m["left_interval"],
                     left_region=m["right_region"], right_region=m["left_region"],
                     offset_seconds=-m["offset_seconds"], aligned_positions=[p[::-1] for p in m["aligned_positions"]],
                     transform={"Identity": "Identity", "Rotate90Clockwise": "Rotate270Clockwise"}[m["transform"]])
            if m["relationship"] in ("LeftExcerpt", "RightExcerpt"):
                m["relationship"] = "RightExcerpt" if m["relationship"] == "LeftExcerpt" else "LeftExcerpt"
        normal.append(dict(m, left="edit", right="target"))
    normal.sort(key=lambda m: (m["left_interval"]["start_seconds"], m["right_interval"]["start_seconds"]))
    require(len(normal) == len(placements), "missing or extraneous interval")
    for m, (q, t, count, transform) in zip(normal, sorted(placements)):
        lossy = mode == "lossy" or (mode == "mixed" and q != 0)
        require(m["sampling_hz"] == hz and
                (0 < m["mean_rgb_error"] <= 16 if lossy else m["mean_rgb_error"] == 0) and
                m["transform"] == transform and m["rate"] == 1 and m["spatial_match"] == "FullFrame",
                "verification mode or independent visual match changed")
        require((m["left_interval"]["start_seconds"], m["left_interval"]["end_seconds"],
                 m["right_interval"]["start_seconds"], m["right_interval"]["end_seconds"]) ==
                (q / hz, (q + count) / hz, t / hz, (t + count) / hz),
                "unique footage or exact planted boundary lost")
        require(m["aligned_positions"] == [[(q + i) / hz, (t + i) / hz] for i in range(count)]
                and m["offset_seconds"] == (t - q) / hz, "changed exact timestamp correspondence")
        require(m["ambiguous"] == (sum(other[0] == q for other in placements) > 1),
                "repeated occurrences must remain explicitly ambiguous")
    return [verified_content(m) for m in normal]


def run(exe, reference, root, hz, mode):
    count, placements, first, oracle_first = fixture(root / "media", hz, mode)
    start = time.monotonic()
    before = scan(reference, first, root / "reference", "replay", count, True, True, hz=hz)
    require(before["suppressed_lookups"] > 0, "ordinary suppression disappeared")
    if mode in ("lossy", "mixed"):
        require(before["saturation_replay"]["attempted_exact_anchor_pairs"] >= 1 and
                len(before["matches"]) == (1 if mode == "mixed" else 0),
                "reference must be the exact-only checkpoint")
    else:
        require(not before["matches"] and before["saturation_replay"]["skipped_budget_pairs"] >= 2,
                "reference coarse-budget gap disappeared")
    previous_seconds = time.monotonic() - start
    baseline = scan(exe, first, root / "ordinary", "default", count, True, hz=hz)
    require(baseline["suppressed_lookups"] == before["suppressed_lookups"] and not baseline["matches"]
            and "saturation_replay" not in baseline, "changed default matching")
    oracle = scan(reference, oracle_first, root / "oracle", "default", count, True, hz=hz)
    require(oracle["suppressed_lookups"] == 0, "edit-first reference oracle must be unsuppressed")
    expected = check(oracle, placements, hz, mode)
    cold = scan(exe, first, root / "cold", "replay", count, True, True, hz=hz)
    start = time.monotonic()
    warm = scan(exe, first, root / "ordinary", "warm-replay", count, False, True, hz=hz)
    for result in (cold, warm):
        actual = check(result, placements, hz, mode)
        require(actual == expected, "changed independent reference evidence")
        if mode == "mixed":
            require(check(before, placements[:1], hz, mode) == actual[:1],
                    "texture pass replaced previously retained exact evidence")
        s = result["saturation_replay"]
        require(s["attempted_exact_anchor_pairs"] >= 1 and s["added_matches"] == len(placements)
                and s["unresolved"] and result["suppressed_lookups"] == baseline["suppressed_lookups"]
                and 0 < s["charged_exact_anchor_setup_work"]
                <= s["charged_long_setup_work"] + s["charged_short_anchor_setup_work"]
                <= s["charged_posting_visits"] <= 12_000_000
                and s["exact_anchor_posting_visits"] + s["texture_anchor_posting_visits"] <= s["posting_visits"]
                <= s["charged_posting_visits"] - s["charged_long_setup_work"] - s["charged_short_anchor_setup_work"]
                and 0 < s["verification_work"] <= 750_000,
                "work or unresolved provenance outside bounded replay")
        if mode == "short":
            require(s["attempted_short_exact_anchor_pairs"] == 2 and s["attempted_long_pairs"] == 0,
                    "short fallback did not run")
        if mode in ("lossy", "mixed"):
            require(s["attempted_texture_anchor_pairs"] >= 1 and s["texture_anchor_posting_visits"] > 0,
                    "texture fallback did not run")
            if mode == "lossy":
                require(s["exact_anchor_posting_visits"] == 0, "lossy case unexpectedly included exact anchors")
        else:
            require(s["exact_anchor_posting_visits"] > 0, "lossless case lost exact anchors")
    require(warm["matches"] == cold["matches"] and warm["saturation_replay"] == cold["saturation_replay"],
            "cold/warm evidence or accounted work changed")
    caches = [payloads(root / d / "cache") for d in ("reference", "ordinary", "oracle", "cold")]
    require(all(p == caches[0] for p in caches), "decoded payloads changed by order or replay")
    print(f"{mode}, {hz} Hz: previous {len(before['matches'])} -> {len(placements)} verified intervals; intact unique gap, "
          f"no negative, exact oracle, zero warm decodes. Old cold {previous_seconds:.3f}s; "
          f"new warm {(time.monotonic()-start):.3f}s (not comparable speed estimates).")
    print(f"Baseline replay: {before['saturation_replay']}")
    print(f"Exact anchor replay: {warm['saturation_replay']}")


def motion_negative(exe, reference, root):
    # Independent low-amplitude texture, identical coarse cell sums,
    # enough temporal variation to fool the preceding ordinary verifier.
    n, q = 8200, 448
    a, b = root / "a-target.mkv", root / "b-independent.mkv"
    raw = root / "source.rgb"
    try:
        with raw.open("wb") as stream:
            for frame in frames(727, n, amplitude=15):
                stream.write(frame)
        with raw.open("rb") as stream:
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
                            "-video_size", "64x64", "-framerate", "8", "-i", "pipe:0",
                            "-an", "-c:v", "ffv1", "-pix_fmt", "bgr0", "-threads", "1", str(a)],
                           stdin=stream, timeout=180, check=True)
    finally:
        raw.unlink(missing_ok=True)
    encode(b, b"".join(frames(991, q, amplitude=15)), 8)

    def report(binary, label, replay):
        from evidence import read_json, report_schema
        output = root / (label + ".json")
        subprocess.run([binary, "find-excerpts", "--sampling", "dense", "--jobs", "2", "--no-progress",
                        "--cache-dir", root / "cache", "--json-report", output,
                        *(["--saturation-replay"] if replay else []), a, b],
                       timeout=180, check=True, stdout=subprocess.DEVNULL)
        result = report_schema(read_json(output))
        require(not result["issues"] and not result["partial_videos"] and
                result["metrics"]["fingerprint_samples"] == n + q, "incomplete negative input")
        return result

    before = report(reference, "previous-replay", True)
    source_fingerprints = payloads(root / "cache")
    previous_default = report(reference, "previous-default", False)
    current_default = report(exe, "current-default", False)
    candidate = report(exe, "candidate-replay", True)
    require(before["matches"] and before["saturation_replay"]["attempted_histogram_pairs"] == 1
            and before["saturation_replay"]["unresolved"],
            "reference false positives must be reproduced")
    require(previous_default["matches"] == current_default["matches"] and
            previous_default["suppressed_lookups"] == current_default["suppressed_lookups"] ==
            candidate["suppressed_lookups"], "default behavior changed")
    require(not candidate["matches"] and candidate["saturation_replay"]["rejected_fine_motion_runs"] > 0
            and candidate["saturation_replay"]["unresolved"]
            and candidate["metrics"]["decoder_processes"] == 0
            and payloads(root / "cache") == source_fingerprints,
            "unrelated motion must remain inconclusive without new decode")
    print(f"Independent near-threshold negative: prior {len(before['matches'])} false alignments -> "
          f"0; {candidate['saturation_replay']['rejected_fine_motion_runs']} candidate runs withheld; "
          "ordinary default and warm fingerprints unchanged.")
    print(candidate["saturation_replay"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--reference", required=True, type=Path)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--standard", action="store_true")
    modes.add_argument("--short", action="store_true")
    modes.add_argument("--lossy", action="store_true")
    modes.add_argument("--mixed", action="store_true")
    modes.add_argument("--motion-negative", action="store_true")
    args = parser.parse_args()
    mode = next((name for name in ("standard", "short", "lossy", "mixed") if getattr(args, name)), "dense")
    with TemporaryDirectory(prefix="uncopy-anchors-") as root:
        if args.motion_negative:
            motion_negative(args.uncopy.resolve(), args.reference.resolve(), Path(root))
        else:
            run(args.uncopy.resolve(), args.reference.resolve(), Path(root), 4 if args.standard else 8, mode)


if __name__ == "__main__":
    main()
