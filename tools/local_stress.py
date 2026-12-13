#!/usr/bin/env python3
"""Measure local retrieval in a mixed library, not just isolated pairs."""
import argparse
from collections import Counter
import itertools
import json
from pathlib import Path
import random
import subprocess
import tempfile
import time

from evidence import alignment, compatible, predicted
from visual_profiles import DURATION, FPS, HEIGHT, WIDTH, encode_source, run

# Expected source/target geometry in the report's 64-unit coordinates.
INSETS = (
    ("aligned", "48:32", "36:8", (0, 0, 64, 64), (24, 8, 32, 32)),
    ("shifted", "48:32", "34:10", (2, 4, 56, 56), (24, 12, 28, 28)),
    ("three-quarter", "72:48", "12:8", (0, 0, 64, 64), (8, 8, 48, 48)),
)


def encode_patterned_source(path, seed):
    """Repeated static checkerboard, independently varying central content."""
    rng = random.Random(seed)
    raw = path.with_suffix(".rgb")
    # Match the thumbnail cell grid so repeated corners survive downsampling.
    with raw.open("wb") as file:
        for _ in range(round(DURATION * FPS) // 4):
            center = [bytes(rng.randrange(16, 240) for _ in range(3)) for _ in range(16)]
            cells = [
                center[((y - 4) // 2) * 4 + (x - 4) // 2]
                if 4 <= x < 12 and 4 <= y < 12
                else bytes([32 if (x + y) % 2 else 224]) * 3
                for y in range(16) for x in range(16)
            ]
            frame = b"".join(cells[(y * 16 // HEIGHT) * 16 + x * 16 // WIDTH]
                             for y in range(HEIGHT) for x in range(WIDTH))
            file.write(frame * 4)
    run(["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format", "rgb24",
         "-video_size", f"{WIDTH}x{HEIGHT}", "-framerate", FPS, "-i", raw,
         "-c:v", "mpeg4", "-q:v", "3", path])
    raw.unlink()


def fixtures(root, seed, distractors, families=2, patterned=0):
    media = root / "media"
    media.mkdir()
    required = {}
    ancestry = {}
    for family in range(families):
        source = media / f"source-{family}.mp4"
        encode_source(source, seed + family)
        ancestry[source.name] = family
        for index, (name, size, position, source_rect, inset_rect) in enumerate(INSETS):
            # Distinct backgrounds: do not accidentally generate true matches
            # between the inset videos because of reused background footage.
            background = root / f"background-{family}-{index}.mp4"
            encode_source(background, seed + 100 + family * 10 + index)
            target = media / f"inset-{family}-{name}.mp4"
            run(["ffmpeg", "-nostdin", "-v", "error", "-filter_complex_threads", "1",
                 "-i", background, "-i", source, "-filter_complex",
                 f"[1:v]trim=start=1.5:end=6.5,setpts=PTS-STARTPTS,scale={size}[in];"
                 f"[0:v][in]overlay={position}:shortest=1",
                 "-c:v", "mpeg4", "-q:v", "5", target])
            required[(source.name, target.name)] = (source_rect, inset_rect)
            ancestry[target.name] = family
    for i in range(distractors):
        dest = media / f"distractor-{i:03}.mp4"
        if i < patterned:
            encode_patterned_source(dest, seed + 1000 + i)
        else:
            raw = root / f"raw-{i}.mp4"
            encode_source(raw, seed + 1000 + i)
            # Common static logo plus independently generated motion.
            run(["ffmpeg", "-nostdin", "-v", "error", "-filter_threads", "1",
                 "-i", raw, "-vf", "drawbox=x=0:y=0:w=24:h=16:color=white:t=fill",
                 "-c:v", "mpeg4", "-q:v", "5", dest])
        ancestry[dest.name] = None
    for i, mode in enumerate(("frozen", "shared-patch")):
        background = root / f"control-background-{i}.mp4"
        encode_source(background, seed + 2000 + i)
        dest = media / f"control-{mode}.mp4"
        transform = ("trim=end_frame=1,scale=48:32" if mode == "frozen"
                     else "crop=24:16:36:24")
        run(["ffmpeg", "-nostdin", "-v", "error", "-filter_complex_threads", "1",
             "-i", background, "-i", media / "source-0.mp4", "-filter_complex",
             f"[1:v]{transform}[patch];[0:v][patch]overlay=36:24",
             "-c:v", "mpeg4", "-q:v", "5", dest])
        # These controls have no designed sustained large-region match.
        ancestry[dest.name] = None
    return media, required, ancestry


def evaluate(report, required, ancestry):
    if (report.get("schema_version") != 1
            or report.get("visual_evidence_only") is not True):
        raise ValueError("unexpected visual schema")
    paths = {Path(v["path"]).name: v["path"] for v in report["videos"]}
    if set(paths) != set(ancestry) or report["issues"] or report["partial_videos"]:
        raise RuntimeError("stress library was not fully decoded")
    local = report["local"]
    rows = []
    hits = set()
    false_pairs = set()
    related_alternatives = 0
    per_file = Counter()
    lookup = {frozenset(pair): pair for pair in required}
    for item in local["matches"]:
        names = [Path(item[side]).name for side in ("left", "right")]
        pair = frozenset(names)
        for name in names:
            per_file[name] += 1
        expected = lookup.get(pair)
        if expected is not None:
            source, target = expected
            _, truth = alignment(paths[source], paths[target], (1.5, 6.5),
                                 (0.0, 5.0), 1.0, -1.5, "Identity", "Crop")
            _, (candidate, _) = predicted(item)
            geometry_error = max(
                abs(item[side + "_region"][k] - v)
                for side, name in zip(("left", "right"), names)
                for k, v in zip(("x", "y", "width", "height"),
                                required[expected][int(name == target)]))
            time_error = max(abs((candidate[2] - truth[2]) * t
                                 + candidate[3] - truth[3])
                             for t in (max(candidate[0][0], truth[0][0]),
                                       min(candidate[0][1], truth[0][1])))
            correct = (geometry_error <= 2
                       and compatible(candidate, truth, 0.5, 0.5))
            rows.append({"pair": list(expected), "aligned": correct,
                         "geometry_error_64": geometry_error,
                         "time_map_error_seconds": time_error})
            if correct:
                hits.add(expected)
            else:
                related_alternatives += 1
        elif (ancestry[names[0]] is not None
              and ancestry[names[0]] == ancestry[names[1]]):
            # Two insets from one source really do share footage. They are
            # not required by the current full-to-inset model, nor negatives.
            related_alternatives += 1
        else:
            false_pairs.add(tuple(sorted(names)))
    negative_pairs = sum(
        ancestry[a] is None or ancestry[b] is None or ancestry[a] != ancestry[b]
        for a, b in itertools.combinations(ancestry, 2))
    strata = {}
    for pair, (_, inset) in required.items():
        name = "three_quarter" if inset[2] == 48 else "half"
        row = strata.setdefault(name, {"required": 0, "aligned": 0})
        row["required"] += 1
        row["aligned"] += int(pair in hits)
    return {
        "files": len(paths), "required_pairs": len(required),
        "recall_by_scale": strata,
        "aligned_pairs": len(hits), "recall": len(hits) / len(required),
        "missed_pairs": [list(pair) for pair in sorted(set(required) - hits)],
        "negative_pairs": negative_pairs,
        "flagged_negative_pairs": [list(pair) for pair in sorted(false_pairs)],
        "related_alternatives": related_alternatives,
        "per_file_retained_matches": dict(sorted(per_file.items())),
        "candidate_details": rows,
        "local_diagnostics": {k: v for k, v in local.items() if k != "matches"},
        "local_matches": len(local["matches"]),
        "scan_metrics": report["metrics"],
    }


def scan(exe, media, dest, required, ancestry, jobs, shard_files=None):
    roots = [media] if isinstance(media, Path) else media
    command = [str(exe), "find-excerpts", "--sampling", "dense", "--local-search"]
    if shard_files is not None:
        command += ["--local-shard-files", str(shard_files)]
    command += ["--no-progress", "--summary", "--jobs", str(jobs), "--json-report",
                str(dest), *map(str, roots)]
    start = time.monotonic()
    result = subprocess.run(command, capture_output=True, timeout=600)
    if result.returncode:
        raise RuntimeError(result.stderr.decode(errors="replace")[-4000:])
    report = json.loads(dest.read_text(encoding="utf-8"))
    row = evaluate(report, required, ancestry)
    if shard_files is not None and row["local_diagnostics"].get("preferred_shard_files") != shard_files:
        raise RuntimeError("local report did not record the requested shard cap")
    row["wall_seconds"] = time.monotonic() - start
    return row, report["matches"], report["local"]["matches"]


def diagnose_misses(exe, media, root, required, ancestry, row, jobs, label):
    results = []
    for i, pair in enumerate(row["missed_pairs"]):
        source, target = pair
        single = {tuple(pair): required[tuple(pair)]}
        pair_ancestry = {name: ancestry[name] for name in pair}
        isolated, _, _ = scan(
            exe, [media / source, media / target],
            root / f"isolated-{label}-{i}.json", single, pair_ancestry, jobs)
        results.append({
            "pair": pair,
            "recovered_in_isolation": isolated["aligned_pairs"] == 1,
            "isolated_candidates": isolated["candidate_details"],
            "isolated_diagnostics": isolated["local_diagnostics"],
        })
    return results


def regression_failures(output, allowed_misses=(), strict=False, complete_caps=()):
    """Gate individual relationships, not just aggregate recall."""
    candidate = output["candidate"]
    failures = []
    if candidate["local_diagnostics"]["skipped_budget"]:
        failures.append("local pass skipped")
    for key in ("ordinary_evidence_equal", "worker_evidence_equal"):
        if output.get(key) is False:
            failures.append(key)
    if strict:
        unexpected = set(map(tuple, candidate["missed_pairs"])) - set(map(tuple, allowed_misses))
        if unexpected:
            failures.append(f"unexpected misses: {sorted(unexpected)}")
        if candidate["flagged_negative_pairs"]:
            failures.append(f"negative alerts: {candidate['flagged_negative_pairs']}")
    if output.get("new_missed_pairs"):
        failures.append(f"new baseline misses: {output['new_missed_pairs']}")
    if output.get("new_negative_pairs"):
        failures.append(f"new baseline negative alerts: {output['new_negative_pairs']}")
    for cap, alternative in output.get("shard_sweep", {}).items():
        if not alternative["ordinary_evidence_equal"]:
            failures.append(f"shard cap {cap}: ordinary evidence changed")
        row = alternative["measurement"]
        if row["local_diagnostics"]["skipped_budget"]:
            failures.append(f"shard cap {cap}: local pass skipped")
        if row["flagged_negative_pairs"]:
            failures.append(f"shard cap {cap}: negative alerts: {row['flagged_negative_pairs']}")
        if int(cap) in complete_caps and row["missed_pairs"]:
            failures.append(f"shard cap {cap}: missed pairs: {row['missed_pairs']}")
    for cap in complete_caps:
        if str(cap) not in output.get("shard_sweep", {}):
            failures.append(f"required shard cap {cap} not measured")
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--distractors", type=int, default=8)
    parser.add_argument("--families", type=int, default=2)
    parser.add_argument("--patterned-distractors", type=int, default=0,
                        help="replace this many distractors with repetitive static backgrounds")
    parser.add_argument("--repeat-jobs", type=int,
                        help="rerun with this worker count and require identical local evidence")
    parser.add_argument("--shard-sweep", type=int, nargs="+", default=[],
                        help="also measure these target-file caps (0 = sample-only)")
    parser.add_argument("--require-complete-caps", type=int, nargs="+", default=[],
                        help="shard-sweep caps that must recover every intended relationship")
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--diagnose-misses", action="store_true",
                        help="rerun missed relationships as isolated file pairs")
    parser.add_argument("--strict", action="store_true",
                        help="fail on unexpected missing relationships or any negative alerts")
    parser.add_argument("--allow-missed-pair", nargs=2, action="append", default=[],
                        metavar=("SOURCE", "TARGET"),
                        help="explicit known missing pair allowed by --strict (repeatable)")
    args = parser.parse_args()
    if (args.seed < 0 or not 0 <= args.distractors <= 128
            or not 0 <= args.patterned_distractors <= args.distractors
            or not 1 <= args.families <= 16 or args.jobs < 1
            or (args.repeat_jobs is not None and args.repeat_jobs < 1)):
        parser.error("invalid seed, distractor count, family count or job count")
    if any(n < 0 for n in args.shard_sweep) or len(set(args.shard_sweep)) != len(args.shard_sweep):
        parser.error("shard sweep caps must be distinct nonnegative integers")
    if not set(args.require_complete_caps).issubset(args.shard_sweep):
        parser.error("--require-complete-caps must name measured shard sweep caps")
    if args.allow_missed_pair and not args.strict:
        parser.error("--allow-missed-pair requires --strict")
    if args.output.exists():
        parser.error("output already exists")
    with tempfile.TemporaryDirectory(prefix="uncopy-local-stress-") as directory:
        root = Path(directory)
        media, required, ancestry = fixtures(root, args.seed, args.distractors,
                                             args.families, args.patterned_distractors)
        unknown = set(map(tuple, args.allow_missed_pair)) - required.keys()
        if unknown:
            parser.error(f"unknown allowed-miss pairs: {sorted(unknown)}")
        output = {"schema_version": 1, "seed": args.seed, "jobs": args.jobs,
                  "distractors": args.distractors, "families": args.families,
                  "patterned_distractors": args.patterned_distractors,
                  "note": "Synthetic mixed-library retrieval; not natural footage accuracy."}
        output["candidate"], ordinary, local = scan(
            args.uncopy.resolve(), media, root / "candidate.json", required,
            ancestry, args.jobs)
        if args.baseline is not None:
            output["baseline"], before, before_local = scan(
                args.baseline.resolve(), media, root / "baseline.json", required,
                ancestry, args.jobs)
            output["ordinary_evidence_equal"] = before == ordinary
            output["local_evidence_equal"] = before_local == local
            old = output["baseline"]
            new = output["candidate"]
            output["new_missed_pairs"] = sorted(
                set(map(tuple, new["missed_pairs"])) - set(map(tuple, old["missed_pairs"])))
            output["new_negative_pairs"] = sorted(
                set(map(tuple, new["flagged_negative_pairs"]))
                - set(map(tuple, old["flagged_negative_pairs"])))
            counters = ("posting_visits", "generated_bins", "supported_fits",
                        "screened_fits", "verified_fits", "suppressed_lookups",
                        "suppressed_votes", "suppressed_fits", "elapsed_seconds")
            output["diagnostic_delta"] = {
                k: new["local_diagnostics"][k] - old["local_diagnostics"][k]
                for k in counters if k in new["local_diagnostics"] and k in old["local_diagnostics"]
            }
        if args.diagnose_misses:
            output["isolated_misses"] = diagnose_misses(
                args.uncopy.resolve(), media, root, required, ancestry,
                output["candidate"], args.jobs, "candidate")
            if args.baseline is not None:
                output["baseline_isolated_misses"] = diagnose_misses(
                    args.baseline.resolve(), media, root, required, ancestry,
                    output["baseline"], args.jobs, "baseline")
        if args.repeat_jobs is not None:
            output["repeat"], repeat_ordinary, repeat_local = scan(
                args.uncopy.resolve(), media, root / "repeat.json", required,
                ancestry, args.repeat_jobs)
            output["repeat_jobs"] = args.repeat_jobs
            output["worker_evidence_equal"] = (ordinary == repeat_ordinary
                                               and local == repeat_local)
        if args.shard_sweep:
            output["shard_sweep"] = {}
            for cap in args.shard_sweep:
                row, alt_ordinary, alt_local = scan(
                    args.uncopy.resolve(), media, root / f"shard-{cap}.json",
                    required, ancestry, args.jobs, shard_files=cap)
                output["shard_sweep"][str(cap)] = {
                    "measurement": row,
                    "ordinary_evidence_equal": ordinary == alt_ordinary,
                    "local_evidence_equal": local == alt_local,
                }
    output["allowed_missed_pairs"] = args.allow_missed_pair
    output["required_complete_caps"] = args.require_complete_caps
    output["regression_failures"] = regression_failures(
        output, args.allow_missed_pair, args.strict, args.require_complete_caps)
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(output, file, indent=2, allow_nan=False)
        file.write("\n")
    row = output["candidate"]
    print(json.dumps({k: row[k] for k in ("files", "recall", "recall_by_scale", "missed_pairs",
                                         "flagged_negative_pairs",
                                         "local_diagnostics", "wall_seconds")}, indent=2))
    if args.baseline is not None:
        print(json.dumps({k: output[k] for k in (
            "ordinary_evidence_equal", "local_evidence_equal", "new_missed_pairs",
            "new_negative_pairs", "diagnostic_delta")}, indent=2))
    if output["regression_failures"]:
        print(json.dumps({"regression_failures": output["regression_failures"]}, indent=2))
    return int(bool(output["regression_failures"]))


if __name__ == "__main__":
    raise SystemExit(main())
