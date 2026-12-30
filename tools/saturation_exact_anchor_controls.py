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


def fixture(root, hz):
    root.mkdir()
    n, seg, gap = (8200, 176, 96) if hz == 8 else (34000, 176, 96)
    high, low = (6010, 71) if hz == 8 else (5011, 199)
    a, b, c, z = (root / f for f in ("a-target.mkv", "b-edit.mkv", "c-negative.mkv", "z-target.mkv"))
    first, second = [], []
    repeated = 16340 if hz == 4 else None
    # Stage raw frames on disk (maximum about 400 MiB) with bounded
    # memory, then encode with an actual subprocess timeout.
    raw = root / "source.rgb"
    try:
        with raw.open("wb") as stream:
            for i, frame in enumerate(frames(226 if hz == 8 else 555, n)):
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
    encode(b, rotate_clockwise(b"".join(first)) + b"".join(frames(993, gap)) + b"".join(second), hz)
    q = 2 * seg + gap
    encode(c, b"".join(frames(883, q)), hz)
    return n + 2 * q, placements, [a, b, c], [b, c, z]


def check(report, placements, hz):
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
        require(m["sampling_hz"] == hz and m["mean_rgb_error"] == 0 and
                m["transform"] == transform and m["rate"] == 1 and m["spatial_match"] == "FullFrame",
                "verification mode or exact visual match changed")
        require((m["left_interval"]["start_seconds"], m["left_interval"]["end_seconds"],
                 m["right_interval"]["start_seconds"], m["right_interval"]["end_seconds"]) ==
                (q / hz, (q + count) / hz, t / hz, (t + count) / hz),
                "unique footage or exact planted boundary lost")
        require(m["aligned_positions"] == [[(q + i) / hz, (t + i) / hz] for i in range(count)]
                and m["offset_seconds"] == (t - q) / hz, "changed exact timestamp correspondence")
        require(m["ambiguous"] == (sum(other[0] == q for other in placements) > 1),
                "repeated occurrences must remain explicitly ambiguous")
    return [verified_content(m) for m in normal]


def run(exe, reference, root, hz):
    count, placements, first, oracle_first = fixture(root / "media", hz)
    start = time.monotonic()
    before = scan(reference, first, root / "reference", "replay", count, True, True, hz=hz)
    require(before["suppressed_lookups"] > 0 and not before["matches"] and
            before["saturation_replay"]["skipped_budget_pairs"] >= 2,
            "preceding coarse-budget gap disappeared")
    previous_seconds = time.monotonic() - start
    baseline = scan(exe, first, root / "ordinary", "default", count, True, hz=hz)
    require(baseline["suppressed_lookups"] == before["suppressed_lookups"] and not baseline["matches"]
            and "saturation_replay" not in baseline, "changed default matching")
    oracle = scan(reference, oracle_first, root / "oracle", "default", count, True, hz=hz)
    require(oracle["suppressed_lookups"] == 0, "edit-first reference oracle must be unsuppressed")
    expected = check(oracle, placements, hz)
    cold = scan(exe, first, root / "cold", "replay", count, True, True, hz=hz)
    start = time.monotonic()
    warm = scan(exe, first, root / "ordinary", "warm-replay", count, False, True, hz=hz)
    for result in (cold, warm):
        require(check(result, placements, hz) == expected, "changed independent reference evidence")
        s = result["saturation_replay"]
        require(s["attempted_exact_anchor_pairs"] >= 1 and s["added_matches"] == len(placements)
                and s["unresolved"] and result["suppressed_lookups"] == baseline["suppressed_lookups"]
                and 0 < s["charged_exact_anchor_setup_work"] <= s["charged_long_setup_work"]
                <= s["charged_posting_visits"] <= 12_000_000
                and 0 < s["exact_anchor_posting_visits"] <= s["posting_visits"]
                <= s["charged_posting_visits"] - s["charged_long_setup_work"]
                and 0 < s["verification_work"] <= 750_000,
                "work or unresolved provenance outside bounded replay")
    require(warm["matches"] == cold["matches"] and warm["saturation_replay"] == cold["saturation_replay"],
            "cold/warm evidence or accounted work changed")
    caches = [payloads(root / d / "cache") for d in ("reference", "ordinary", "oracle", "cold")]
    require(all(p == caches[0] for p in caches), "decoded payloads changed by order or replay")
    print(f"{hz} Hz: previous 0 -> {len(placements)} verified intervals; intact unique gap, "
          f"no negative, exact oracle, zero warm decodes. Old cold {previous_seconds:.3f}s; "
          f"new warm {(time.monotonic()-start):.3f}s (not comparable speed estimates).")
    print(f"Baseline replay: {before['saturation_replay']}")
    print(f"Exact anchor replay: {warm['saturation_replay']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--reference", required=True, type=Path)
    parser.add_argument("--standard", action="store_true")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="uncopy-anchors-") as root:
        run(args.uncopy.resolve(), args.reference.resolve(), Path(root), 4 if args.standard else 8)


if __name__ == "__main__":
    main()
