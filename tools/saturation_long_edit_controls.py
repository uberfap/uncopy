#!/usr/bin/env python3
"""Independent lossless CLI oracle for reordered saturated longer-query replay."""
import argparse
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

from decoder_benchmark import payloads
from evidence import read_json, report_schema, require
from saturation_replay_controls import encode, frames, rotate_clockwise, verified_content

HZ = 8
STRIDE = 64 * 64 * 3


def fixture(root, boundary):
    root.mkdir()
    count, segment, gap, low_start = (2049, 20, 25, 31) if boundary else (2080, 48, 24, 32)
    high_start = 930
    source = b"".join(frames(73, count))
    first = rotate_clockwise(source[high_start * STRIDE:(high_start + segment) * STRIDE])
    second = source[low_start * STRIDE:(low_start + segment) * STRIDE]
    query_count = 2 * segment + gap
    target = root / "a-target.mkv"
    target_last = root / "z-target.mkv"
    edit = root / "b-edit.mkv"
    negative = root / "c-negative.mkv"
    encode(target, source)
    shutil.copyfile(target, target_last)
    encode(edit, first + b"".join(frames(881, gap)) + second)
    encode(negative, b"".join(frames(91, query_count)))
    return (count, query_count, [(0, high_start, segment, "Rotate270Clockwise"),
                                 (segment + gap, low_start, segment, "Identity")],
            [target, edit, negative], [edit, negative, target_last])


def scan(exe, files, run, label, expected_samples, cold, replay=False, hz=HZ):
    run.mkdir(parents=True, exist_ok=True)
    output = run / f"{label}.json"
    subprocess.run([exe, "find-excerpts", "--sampling", "dense" if hz == 8 else "standard", "--jobs", "2",
                    "--no-progress", "--cache-dir", run / "cache", "--json-report", output,
                    *(["--saturation-replay"] if replay else []), *files],
                   timeout=180, check=True, stdout=subprocess.DEVNULL)
    report = report_schema(read_json(output))
    metrics = report["metrics"]
    require(report["sampling_hz"] == hz and not report["issues"] and not report["partial_videos"],
            f"fixture must decode complete {hz}Hz visual evidence")
    require([Path(v["path"]).name for v in report["videos"]] == [p.name for p in files],
            "unintended file ordering")
    require(metrics["fingerprint_samples"] == expected_samples and metrics["discovered_files"] == 3,
            "fixture sample count changed")
    require(metrics["decoder_processes"] == (3 if cold else 0)
            and metrics["decoded_samples"] == (expected_samples if cold else 0),
            "expected one decoder per cold input and none on warm replay")
    return report


def check(report, placements, hz=HZ):
    require(len(report["matches"]) == len(placements), "missing or extraneous alignment")
    normalized = []
    for match in report["matches"]:
        left, right = (Path(match[side]).name for side in ("left", "right"))
        require({left, right} in ({"a-target.mkv", "b-edit.mkv"}, {"z-target.mkv", "b-edit.mkv"}),
                "independent negative was matched")
        edit_left = left == "b-edit.mkv"
        n = dict(match, left="edit", right="target")
        if not edit_left:
            n.update(left_interval=match["right_interval"], right_interval=match["left_interval"],
                     left_region=match["right_region"], right_region=match["left_region"],
                     offset_seconds=-match["offset_seconds"],
                     transform={"Identity": "Identity", "Rotate90Clockwise": "Rotate270Clockwise"}[match["transform"]],
                     aligned_positions=[p[::-1] for p in match["aligned_positions"]])
            if match["relationship"] in ("LeftExcerpt", "RightExcerpt"):
                n["relationship"] = "RightExcerpt" if match["relationship"] == "LeftExcerpt" else "LeftExcerpt"
        normalized.append(n)
    normalized.sort(key=lambda m: m["left_interval"]["start_seconds"])
    for m, (edit_start, source_start, count, transform) in zip(normalized, placements):
        require(m["transform"] == transform and m["mean_rgb_error"] == 0 and m["sampling_hz"] == hz
                and m["spatial_match"] == "FullFrame" and m["rate"] == 1,
                "changed lossless orientation or verification evidence")
        require((m["left_interval"]["start_seconds"], m["left_interval"]["end_seconds"],
                 m["right_interval"]["start_seconds"], m["right_interval"]["end_seconds"])
                == (edit_start / hz, (edit_start + count) / hz, source_start / hz, (source_start + count) / hz),
                "unique gap or exact planted interval was lost")
        require(m["offset_seconds"] == (source_start - edit_start) / hz
                and m["aligned_positions"] == [[(edit_start + i) / hz, (source_start + i) / hz] for i in range(count)],
                "changed exact aligned timestamps")
    return [verified_content(m) for m in normalized]


def run(exe, root, boundary):
    source, query, placements, target_first, edit_first = fixture(root / "media", boundary)
    count = source + 2 * query
    ordinary = scan(exe, target_first, root / "ordinary", "default", count, True)
    require(not ordinary["matches"] and ordinary["suppressed_lookups"] > 0
            and "saturation_replay" not in ordinary, "default matcher changed or suppression control disappeared")
    oracle = scan(exe, edit_first, root / "oracle", "default", count, True)
    require(oracle["suppressed_lookups"] == 0, "edit-first oracle must be unsuppressed")
    expected = check(oracle, placements)
    cold = scan(exe, target_first, root / "cold", "replay", count, True, True)
    warm = scan(exe, target_first, root / "ordinary", "warm-replay", count, False, True)
    for report in (cold, warm):
        require(check(report, placements) == expected, "changed exact unsuppressed verified content")
        stats = report["saturation_replay"]
        require(stats["triggered_short_clips"] == 0 and stats["triggered_long_clips"] == 2
                and stats["attempted_pairs"] == stats["attempted_long_pairs"] == 3
                and stats["skipped_long_queries"] == stats["skipped_target_pairs"] == stats["skipped_budget_pairs"]
                == stats["truncated_pairs"] == 0 and stats["added_matches"] == 2 and stats["unresolved"]
                and report["suppressed_lookups"] == ordinary["suppressed_lookups"],
                "unexpected longer-query replay provenance")
        envelope = (2 * source * query + query * query) * 8 * 2
        require(stats["posting_visits"] <= envelope
                and stats["charged_posting_visits"] == envelope + stats["charged_long_setup_work"]
                and stats["charged_long_setup_work"] > 0 and stats["charged_posting_visits"] <= 12_000_000
                and 0 < stats["verification_work"] <= 750_000, "longer-query work exceeds bounded charge")
    require(cold["matches"] == warm["matches"] and cold["saturation_replay"] == warm["saturation_replay"],
            "warm-cache evidence changed")
    require(payloads(root / "cold" / "cache") == payloads(root / "ordinary" / "cache") == payloads(root / "oracle" / "cache"),
            "sort order or replay changed decoded fingerprint payloads")
    print(f"{source}-frame source, {query}-frame edit: two exact reordered intervals, unique gap retained, "
          f"zero negative, {ordinary['suppressed_lookups']} ordinary suppressed lookups, "
          f"{cold['saturation_replay']['charged_posting_visits']} charged, no warm decoder")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--boundary", action="store_true", help="Use the minimum 65-sample query and 2049-sample source")
    args = parser.parse_args()
    exe = args.uncopy.resolve()
    with TemporaryDirectory(prefix="uncopy-long-edit-") as temporary:
        run(exe, Path(temporary), args.boundary)


if __name__ == "__main__":
    main()
