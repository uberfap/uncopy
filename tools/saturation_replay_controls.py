#!/usr/bin/env python3
"""Exercise saturated-band replay with a lossless, position-known CLI fixture."""
import argparse
import json
from pathlib import Path
import random
import shutil
import subprocess
from tempfile import TemporaryDirectory

from decoder_benchmark import payloads
from evidence import read_json, report_schema, require


HZ = 8
SOURCE_FRAMES = 2080
START = 931
QUERY_FRAMES = 42


def frames(seed, count, amplitude=45):
    """Fixed per-cell band averages, independent randomized fine texture."""
    rng = random.Random(seed)
    for _ in range(count):
        grid = bytearray(256)
        for cell in range(16):
            shade = 70 + 7 * cell
            pixels = rng.sample([shade - amplitude] * 8 + [shade + amplitude] * 8, 16)
            x, y = 4 * (cell % 4), 4 * (cell // 4)
            for row in range(4):
                first = 16 * (y + row) + x
                grid[first:first + 4] = bytes(pixels[4 * row:4 * row + 4])
        rows = [b"".join(bytes((gray,)) * 12 for gray in grid[j:j + 16])
                for j in range(0, 256, 16)]
        yield b"".join(row * 4 for row in rows)


def encode(path, rgb, hz=HZ):
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
                    "-video_size", "64x64", "-framerate", str(hz), "-i", "pipe:0",
                    "-an", "-c:v", "ffv1", "-pix_fmt", "bgr0", "-threads", "1", str(path)],
                   input=rgb, check=True, timeout=60)


def rotate_clockwise(rgb):
    width = 64
    stride = width * width * 3
    positions = [3 * ((width - 1 - x) * width + y) for y in range(width) for x in range(width)]
    return b"".join(rgb[base + pos:base + pos + 3]
                    for base in range(0, len(rgb), stride) for pos in positions)


def fixture(root, rotated):
    root.mkdir()
    source = b"".join(frames(73, SOURCE_FRAMES))
    size = 64 * 64 * 3
    target_first = root / "a-target.mkv"
    target_last = root / "z-target.mkv"
    query = root / "b-query.mkv"
    negative = root / "c-negative.mkv"
    encode(target_first, source)
    shutil.copyfile(target_first, target_last)
    excerpt = source[size * START:size * (START + QUERY_FRAMES)]
    encode(query, rotate_clockwise(excerpt) if rotated else excerpt)
    encode(negative, b"".join(frames(91, QUERY_FRAMES)))
    return {"target_first": [target_first, query, negative],
            "short_first": [query, negative, target_last]}


def scan(exe, files, root, phase, replay=(), source_frames=SOURCE_FRAMES):
    root.mkdir(parents=True, exist_ok=True)
    output = root / (phase + ".json")
    command = [exe, "find-excerpts", "--sampling", "dense", "--jobs", "2",
               "--no-progress", "--cache-dir", root / "cache", "--json-report", output,
               *replay, *files]
    subprocess.run(command, timeout=180, check=True, stdout=subprocess.DEVNULL)
    report = report_schema(read_json(output))
    metrics = report["metrics"]
    require(report["sampling_hz"] == HZ and not report["issues"] and not report["partial_videos"]
            and not report["timeline_recovered"] and not report["decoder"]["software_fallbacks"],
            "fixture must have full 8 Hz ordinary software evidence")
    require([Path(v["path"]).name for v in report["videos"]] == [p.name for p in files],
            "CLI did not analyze all three inputs in the intended pathname order")
    require(metrics["discovered_files"] == 3 and metrics["fingerprint_samples"] == source_frames + 2 * QUERY_FRAMES,
            "fixture sample counts changed")
    fresh = phase == "cold"
    require(metrics["decoder_processes"] == (3 if fresh else 0)
            and metrics["decoded_samples"] == (source_frames + 2 * QUERY_FRAMES if fresh else 0),
            "expected one decode per cold input and no warm decode")
    return report


def check_planted_alignment(report, files, rotated):
    require(len(report["matches"]) == 1, "expected one exact positive alignment and no negative or duplicate alignments")
    match, = report["matches"]
    query = "b-query.mkv"
    target, = (p.name for p in files if p.name.endswith("-target.mkv"))
    left, right = (Path(match[side]).name for side in ("left", "right"))
    require({left, right} == {target, query}, "unexpected alignment, including possible negative match")
    target_on_left = left == target
    intervals = {
        left: match["left_interval"],
        right: match["right_interval"],
    }
    require((intervals[target]["start_seconds"], intervals[target]["end_seconds"])
            == (START / HZ, (START + QUERY_FRAMES) / HZ)
            and (intervals[query]["start_seconds"], intervals[query]["end_seconds"]) == (0, QUERY_FRAMES / HZ),
            "changed exact target or query bounds")
    positions = [[(START + i) / HZ, i / HZ] for i in range(QUERY_FRAMES)]
    if not target_on_left:
        positions = [pair[::-1] for pair in positions]
    require(match["aligned_positions"] == positions and match["rate"] == 1
            and match["offset_seconds"] == (-START if target_on_left else START) / HZ,
            "changed exact frame correspondence")
    transform = ("Rotate90Clockwise" if target_on_left else "Rotate270Clockwise") if rotated else "Identity"
    require(match["transform"] == transform and match["spatial_match"] == "FullFrame"
            and match["relationship"] == ("RightExcerpt" if target_on_left else "LeftExcerpt")
            and match["sampling_hz"] == HZ and match["mean_rgb_error"] == 0,
            "changed verified relationship, transform or pixel error")

    # Normalize only direction and generated file roles. Everything else in
    # the verified record must match the short-first unsuppressed oracle.
    normalized = dict(match, left="target", right="query")
    if not target_on_left:
        normalized.update(
            offset_seconds=-match["offset_seconds"], relationship="RightExcerpt",
            transform="Rotate90Clockwise" if rotated else "Identity",
            left_interval=match["right_interval"], right_interval=match["left_interval"],
            left_region=match["right_region"], right_region=match["left_region"],
            aligned_positions=[pair[::-1] for pair in positions],
        )
    return normalized


def baseline(exe, cases, root, rotated, label="Reference"):
    reports = {}
    for name, files in cases.items():
        reports[name] = scan(exe, files, root / name, "cold")
    long = reports["target_first"]
    require(not long["matches"] and long["suppressed_lookups"] == 504,
            "reference build no longer reproduces the saturated fixture miss")
    metrics = long["metrics"]["matching"]
    require({m["sampling_hz"] for m in metrics} == {4, 8}
            and all(m["suppressed_band_histogram"][-1] > 0 and m["fully_suppressed_samples"] == 0
                    for m in metrics), "fixture no longer exercises orientation-specific suppression")
    short = reports["short_first"]
    require(short["suppressed_lookups"] == 0, "short-first reference must be the unsuppressed oracle")
    canonical = check_planted_alignment(short, cases["short_first"], rotated)
    fingerprints = payloads(root / "short_first" / "cache")
    require(fingerprints == payloads(root / "target_first" / "cache"),
            "reference sort order changed decoded fingerprint payloads")
    require(all("saturation_replay" not in report for report in reports.values()),
            "default scan unexpectedly enabled replay")
    print(f"{label}: long-first 504 suppressed lookups and no match; short-first one exact unsuppressed excerpt")
    return canonical, fingerprints


def check_replay_provenance(report, target_first):
    stats = report.get("saturation_replay")
    require(isinstance(stats, dict), "opt-in scan is missing its saturation replay report")
    expected = dict(
        triggered_short_clips=2 if target_first else 0,
        partial_band_short_clips=0,
        attempted_pairs=2 if target_first else 0,
        skipped_target_pairs=0,
        skipped_existing_pairs=0,
        replayed_existing_pairs=0,
        redundant_matches=0,
        skipped_budget_pairs=0,
        truncated_pairs=0,
        added_matches=1 if target_first else 0,
        unresolved=target_first,
    )
    require(all(stats.get(key) == value for key, value in expected.items()),
            "unexpected replay or unresolved provenance")
    visits = stats.get("posting_visits")
    require(type(visits) is int and (0 < visits <= 2 * QUERY_FRAMES * SOURCE_FRAMES * 8 * 2
                                     if target_first else visits == 0),
            "replay work missing, unnecessary or outside this fixture's budget")
    charge = 2 * QUERY_FRAMES * SOURCE_FRAMES * 8 * 2 if target_first else 0
    require(stats["charged_posting_visits"] == charge
            and all((stats[key] > 0) == target_first for key in ("peak_index_bytes", "peak_view_bytes")),
            "replay charged-work/buffer estimates inconsistent with attempted work")
    verification = stats.get("verification_work")
    require(type(verification) is int and (0 < verification <= 750_000 if target_first else verification == 0),
            "verification work missing, unnecessary or outside the documented scan budget")
    require(report["suppressed_lookups"] == (504 if target_first else 0),
            "opt-in replay altered ordinary suppression accounting")


def verified_content(match):
    # The digest binds raw ordered left/right pairs, not their normalized order.
    return {key: value for key, value in match.items()
            if key not in ("review", "alignment_evidence_blake3")}


def candidate(exe, cases, root, replay, rotated, oracle=None):
    canonical, fingerprints = oracle if oracle is not None else (None, None)
    for name, files in cases.items():
        run = root / name
        cold = scan(exe, files, run, "cold", replay)
        evidence = check_planted_alignment(cold, files, rotated)
        if canonical is None:
            canonical = evidence
        require(verified_content(canonical) == verified_content(evidence),
                "candidate changed canonical unsuppressed alignment evidence")
        if replay:
            check_replay_provenance(cold, name == "target_first")
        exact = payloads(run / "cache")
        if fingerprints is None:
            fingerprints = exact
        require(fingerprints == exact, "sort order or replay changed decoded fingerprint payloads")
        warm = scan(exe, files, run, "warm", replay)
        check_planted_alignment(warm, files, rotated)
        if replay:
            check_replay_provenance(warm, name == "target_first")
            require(cold["saturation_replay"] == warm["saturation_replay"],
                    "warm replay changed work or unresolved provenance")
        require(cold["matches"] == warm["matches"] and payloads(run / "cache") == exact,
                "warm replay changed alignment evidence or decoded payloads")
    print("Candidate: both sort orders recovered the exact excerpt, no negative or duplicate, zero warm decodes")



EXPANDED_SOURCE_FRAMES = 4200
EXPANDED_ORIGINAL = 32
EXPANDED_COPY = EXPANDED_SOURCE_FRAMES - QUERY_FRAMES


def shift_first_cell(rgb):
    """Shift the first thumbnail cell enough to change one of four band keys."""
    shifted = bytearray(rgb)
    stride = 64 * 64 * 3
    for base in range(0, len(rgb), stride):
        for y in range(16):
            start = base + y * 64 * 3
            shifted[start:start + 16 * 3] = bytes(x + 8 for x in shifted[start:start + 16 * 3])
    return bytes(shifted)


def expanded_fixture(root):
    root.mkdir(parents=True)
    source = bytearray(b"".join(frames(1261, EXPANDED_SOURCE_FRAMES)))
    size = 64 * 64 * 3
    query = shift_first_cell(source[size * EXPANDED_ORIGINAL:
                                    size * (EXPANDED_ORIGINAL + QUERY_FRAMES)])
    source[size * EXPANDED_COPY:] = query
    target_first = root / "a-target.mkv"
    target_last = root / "z-target.mkv"
    query_path = root / "b-query.mkv"
    negative = root / "c-negative.mkv"
    encode(target_first, source)
    shutil.copyfile(target_first, target_last)
    encode(query_path, query)
    encode(negative, shift_first_cell(b"".join(frames(91, QUERY_FRAMES))))
    return {"target_first": [target_first, query_path, negative],
            "short_first": [query_path, negative, target_last]}


def expanded_alignments(report, files, expected_offsets):
    """Normalize direction, without treating candidate counts as ground truth."""
    target, = (p.name for p in files if p.name.endswith("-target.mkv"))
    canonical = {}
    for match in report["matches"]:
        left, right = (Path(match[side]).name for side in ("left", "right"))
        require({left, right} == {target, "b-query.mkv"}, "unexpected expanded fixture match")
        target_on_left = left == target
        target_interval = match["left_interval"] if target_on_left else match["right_interval"]
        query_interval = match["right_interval"] if target_on_left else match["left_interval"]
        start = target_interval["start_seconds"]
        require(start in expected_offsets and start not in canonical, "unknown or repeated occurrence")
        require(target_interval["end_seconds"] == start + QUERY_FRAMES / HZ
                and query_interval["start_seconds"] == 0
                and query_interval["end_seconds"] == QUERY_FRAMES / HZ,
                "changed expanded fixture bounds")
        positions = [[start + i / HZ, i / HZ] for i in range(QUERY_FRAMES)]
        require(match["aligned_positions"] == (positions if target_on_left else [p[::-1] for p in positions])
                and match["offset_seconds"] == (-start if target_on_left else start)
                and match["rate"] == 1 and match["transform"] == "Identity"
                and match["sampling_hz"] == HZ and match["spatial_match"] == "FullFrame"
                and match["mean_rgb_error"] == (0.5 if start == EXPANDED_ORIGINAL / HZ else 0),
                "changed expanded fixture evidence")
        require(match["relationship"] == ("RightExcerpt" if target_on_left else "LeftExcerpt"),
                "changed expanded fixture relationship")
        normalized = dict(match, left="target", right="query")
        if not target_on_left:
            normalized.update(offset_seconds=-start, relationship="RightExcerpt",
                              left_interval=target_interval, right_interval=query_interval,
                              left_region=match["right_region"], right_region=match["left_region"],
                              aligned_positions=positions)
        canonical[start] = verified_content(normalized)
    require(set(canonical) == set(expected_offsets), "missing expanded fixture occurrence")
    return canonical


def expanded_candidate(exe, root, replay):
    cases = expanded_fixture(root / "media")
    offsets = {EXPANDED_ORIGINAL / HZ, EXPANDED_COPY / HZ}
    original, copied = EXPANDED_ORIGINAL / HZ, EXPANDED_COPY / HZ
    first = scan(exe, cases["target_first"], root / "default", "cold",
                 source_frames=EXPANDED_SOURCE_FRAMES)
    baseline = expanded_alignments(first, cases["target_first"], {copied})
    require(first["suppressed_lookups"] > 0
            and all(m["suppressed_band_histogram"][-1] == 0 for m in first["metrics"]["matching"]),
            "expanded fixture must have only partial oriented band losses")
    oracle = scan(exe, cases["short_first"], root / "oracle", "cold",
                  source_frames=EXPANDED_SOURCE_FRAMES)
    require(oracle["suppressed_lookups"] == 0, "expanded oracle must be unsuppressed")
    expected = expanded_alignments(oracle, cases["short_first"], offsets)
    cold = scan(exe, cases["target_first"], root / "replay", "cold", replay,
                source_frames=EXPANDED_SOURCE_FRAMES)
    recovered = expanded_alignments(cold, cases["target_first"], offsets)
    require(expected == recovered, "expanded replay does not equal unsuppressed oracle")
    # Ambiguity is derived from all alternatives; the retained measurement
    # itself must be unchanged. Compare all other baseline fields.
    require(dict(baseline[copied], ambiguous=True) == recovered[copied],
            "replay replaced a baseline measurement")
    require(recovered[original]["ambiguous"] and recovered[copied]["ambiguous"],
            "new competing alignment did not mark both occurrences ambiguous")
    stats = cold["saturation_replay"]
    expected_stats = dict(triggered_short_clips=2, partial_band_short_clips=2,
                          attempted_pairs=2, skipped_target_pairs=0, skipped_existing_pairs=0,
                          replayed_existing_pairs=1, redundant_matches=1,
                          skipped_budget_pairs=0, truncated_pairs=0, added_matches=1, unresolved=True)
    require(all(stats.get(key) == value for key, value in expected_stats.items()),
            "unexpected expanded replay provenance")
    require(first["suppressed_lookups"] == cold["suppressed_lookups"]
            and stats["charged_posting_visits"] == 2 * QUERY_FRAMES * EXPANDED_SOURCE_FRAMES * 8 * 2
            and 0 < stats["posting_visits"] <= stats["charged_posting_visits"]
            and stats["peak_index_bytes"] > 0 and stats["peak_view_bytes"] > 0
            and 0 < stats["verification_work"] <= 750_000,
            "expanded replay changed baseline counters or exceeded work bounds")
    exact = payloads(root / "replay" / "cache")
    require(exact == payloads(root / "oracle" / "cache") == payloads(root / "default" / "cache"),
            "expanded replay changed fingerprint payloads")
    warm = scan(exe, cases["target_first"], root / "replay", "warm", replay,
                source_frames=EXPANDED_SOURCE_FRAMES)
    require(cold["matches"] == warm["matches"] and cold["saturation_replay"] == warm["saturation_replay"]
            and payloads(root / "replay" / "cache") == exact,
            "expanded warm replay did not preserve evidence")
    print("Expanded candidate: recovered both occurrences from a 4,200-fingerprint target with partial "
          "band loss, preserved the baseline match, no negative or duplicate, zero warm decodes")
    print("Expanded replay stats:", json.dumps(stats, sort_keys=True))
    print("Expanded media scan wall seconds (default/oracle/cold replay/warm replay):",
          [r["metrics"]["elapsed_seconds"] for r in (first, oracle, cold, warm)])

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, help="known pre-fix CLI that reproduces the miss")
    parser.add_argument("--uncopy", type=Path, help="candidate CLI to test")
    parser.add_argument("--replay-flag", action="append", default=[],
                        help="additional candidate argument, e.g. --replay-flag=--saturation-replay")
    parser.add_argument("--orientation", choices=("identity", "clockwise", "both"), default="both",
                        help="include the lossless 90 degree rotation control (default: both)")
    parser.add_argument("--expanded", action="store_true",
                        help="also check partial-band loss, larger targets and previously matched pairs")
    parser.add_argument("--check-default", action="store_true",
                        help="also check that the opt-in candidate without replay flags matches the reference behavior")
    args = parser.parse_args()
    if args.expanded and (args.uncopy is None or not args.replay_flag):
        parser.error("--expanded requires a candidate CLI and replay flags")
    if args.check_default and (args.uncopy is None or not args.replay_flag):
        parser.error("--check-default requires a candidate CLI and replay flags")
    if args.reference is None and args.uncopy is None:
        parser.error("provide a reference and/or candidate CLI")
    with TemporaryDirectory(prefix="uncopy-saturation-") as work:
        root = Path(work)
        variants = ("identity", "clockwise") if args.orientation == "both" else (args.orientation,)
        for variant in variants:
            print(f"{variant} fixture:")
            group = root / variant
            rotated = variant == "clockwise"
            cases = fixture(group, rotated)
            oracle = None
            if args.reference is not None:
                oracle = baseline(args.reference.resolve(strict=True), cases, group / "reference", rotated)
            if args.uncopy is not None:
                exe = args.uncopy.resolve(strict=True)
                if args.check_default:
                    default = baseline(exe, cases, group / "candidate-default", rotated, label="Candidate default")
                    require(oracle is None or default == oracle, "candidate default differs from reference oracle")
                    oracle = default
                candidate(exe, cases, group / "candidate-replay", args.replay_flag, rotated, oracle)
        if args.expanded:
            expanded_candidate(args.uncopy.resolve(strict=True), root / "expanded", args.replay_flag)


if __name__ == "__main__":
    main()
