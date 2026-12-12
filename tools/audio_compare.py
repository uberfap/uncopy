#!/usr/bin/env python3
"""Compare acoustic reports exactly and summarize performance without exporting paths."""
import argparse
from collections import Counter
import json
from pathlib import Path

COUNTERS = ("decoded_files", "fingerprint_frames", "indexed_landmarks",
            "suppressed_lookups", "suppressed_offsets", "suppressed_hypotheses")
STAGES = ("discovery_ms", "decode_ms", "index_ms", "search_ms")


def check(report):
    if (report.get("schema_version") != 1
            or report.get("audio_evidence_only") is not True
            or report.get("time_origin") != "decoded_pcm"):
        raise ValueError("unsupported acoustic report")
    for key in ("matches", "issues"):
        if not isinstance(report.get(key), list):
            raise ValueError(f"missing report list: {key}")
    if any(key not in report for key in COUNTERS):
        raise ValueError("missing retrieval counters")


def records(rows):
    return Counter(json.dumps(row, sort_keys=True, allow_nan=False) for row in rows)


def timing(report):
    performance = report.get("performance") or {}
    if all(key in performance for key in STAGES):
        return sum(performance[key] for key in STAGES)
    return None


def compare(before, after):
    check(before)
    check(after)
    old, new = records(before["matches"]), records(after["matches"])
    removed, added = sum((old - new).values()), sum((new - old).values())
    changed = {key: {"before": before[key], "after": after[key]}
               for key in COUNTERS if before[key] != after[key]}
    ordered = before["matches"] == after["matches"]
    issues_equal = before["issues"] == after["issues"]
    t0, t1 = timing(before), timing(after)
    return {
        "evidence_equal": ordered and issues_equal and not changed,
        "matches_equal_in_order": ordered,
        "issues_equal_in_order": issues_equal,
        "before_matches": len(before["matches"]),
        "after_matches": len(after["matches"]),
        "removed_matches": removed,
        "added_matches": added,
        "changed_retrieval_counters": changed,
        "before_stage_ms": t0,
        "after_stage_ms": t1,
        "speedup": t0 / t1 if t0 is not None and t1 is not None and t1 > 0 else None,
        "before_performance": before.get("performance"),
        "after_performance": after.get("performance"),
        "before_cache": before.get("cache"),
        "after_cache": after.get("cache"),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.output is not None and args.output.exists():
        parser.error("output already exists")
    try:
        before = json.loads(args.before.read_text(encoding="utf-8"))
        after = json.loads(args.after.read_text(encoding="utf-8"))
        result = compare(before, after)
        rendered = json.dumps(result, indent=2, allow_nan=False)
        if args.output is not None:
            with args.output.open("x", encoding="utf-8") as file:
                file.write(rendered + "\n")
        print(rendered)
    except (OSError, ValueError, TypeError) as error:
        parser.error(str(error))
    return int(not result["evidence_equal"])


if __name__ == "__main__":
    raise SystemExit(main())
