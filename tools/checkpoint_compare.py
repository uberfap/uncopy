"""Compare two complete checkpoint suites; keep evidence and timing separate."""
import argparse
import json
import math
from pathlib import Path
import re
from statistics import median

from evidence import compare, read_json, report_schema, require


def row_key(row):
    trial, batch, continuous, phase = (row[k] for k in ("trial", "batch", "continuous", "phase"))
    require(type(trial) is int and trial >= 1, "invalid trial")
    require(batch is None or type(batch) is int and 1 <= batch <= 8, "invalid batch")
    require(type(continuous) is bool and (batch is not None or not continuous),
            "invalid continuous profile")
    require(phase in ("cold", "warm"), "invalid phase")
    return trial, batch, continuous, phase


def checked_rows(summary):
    require(summary["schema_version"] == 1 and summary["valid"] is True,
            "suite incomplete or failed")
    require(summary.get("status", "complete") == "complete", "suite still running")
    repeats = summary["repeats"]
    require(type(repeats) is int and 1 <= repeats <= 10, "invalid repeat count")
    rows = {}
    for row in summary["rows"]:
        key = row_key(row)
        require(key not in rows, "duplicate pass")
        require(row["exit_code"] == 0 and row["problems"] == [], "invalid pass")
        require(row.get("requested_decoder_threads", 1) == summary.get("decoder_threads", 1),
                "pass decoder thread setting differs from suite")
        require(key[1:] == (None, False, "cold")
                or (row.get("evidence_equal") is True and row.get("payload_equal") is True),
                "missing within-suite parity")
        payload = row["fingerprint_payload_sha256"]
        require(isinstance(payload, list) and bool(payload)
                and all(isinstance(s, str) and re.fullmatch(r"[0-9a-f]{64}", s) for s in payload),
                "invalid payload digests")
        for field in ("wall_seconds", "decode_seconds", "grid_spool_bytes"):
            value = row[field]
            require(type(value) in (float, int) and math.isfinite(value) and value >= 0,
                    "invalid timing or spool counter")
        rows[key] = row
    profiles = {(batch, continuous) for _, batch, continuous, _ in rows}
    require((None, False) in profiles and len(profiles) > 1, "missing benchmark profiles")
    expected = {(trial, batch, continuous, phase)
                for trial in range(1, repeats + 1)
                for batch, continuous in profiles for phase in ("cold", "warm")}
    require(set(rows) == expected, "incomplete profile matrix")
    require(summary.get("planned_passes", len(rows)) == len(rows), "wrong planned pass count")
    if "planned_profiles" in summary:
        planned = [(p["batch"], p["continuous"]) for p in summary["planned_profiles"]]
        require(len(planned) == len(profiles) and set(planned) == profiles,
                "wrong planned profiles")
    return rows


def report_for(root, key, generated):
    trial, batch, continuous, phase = key
    path = root / f"trial-{trial}-batch-{batch}-continuous-{int(continuous)}" / (phase + ".json")
    report = report_schema(read_json(path))
    require(not report["issues"] and not report["partial_videos"], "incomplete evidence report")
    if not generated:
        return report
    # The generated checkpoint fixture contract always creates these two
    # distinct names. Normalize only complete exact path values, not substrings.
    mapping = {}
    for video in report["videos"]:
        source = video["path"]
        name = source.replace("\\", "/").rsplit("/", 1)[-1]
        require(name in ("source.mp4", "padded.mp4") and name not in mapping.values(),
                "unexpected generated video identity")
        mapping[source] = name
    require(len(mapping) == 2, "missing generated video")

    def normalize(value):
        if isinstance(value, str):
            return mapping.get(value, value)
        if isinstance(value, list):
            return [normalize(v) for v in value]
        if isinstance(value, dict):
            return {k: normalize(v) for k, v in value.items()}
        return value

    return normalize(report)


def compare_suites(before_path, after_path):
    before_path, after_path = map(Path, (before_path, after_path))
    before, after = map(read_json, (before_path, after_path))
    for field in ("inputs", "platform", "ffmpeg", "ffprobe", "seconds", "jobs", "repeats", "generated"):
        require(before[field] == after[field], f"suite provenance differs: {field}")
    require(isinstance(before["inputs"], list) and len(before["inputs"]) >= 2,
            "missing input identities")
    require(before.get("decoder_threads", 1) == after.get("decoder_threads", 1),
            "suite provenance differs: decoder_threads")
    a, b = map(checked_rows, (before, after))
    require(set(a) == set(b), "benchmark matrices differ")
    mismatches = []
    for key in a:
        left = report_for(before_path.parent, key, before["generated"])
        right = report_for(after_path.parent, key, after["generated"])
        require(len(left["videos"]) == len(right["videos"]) == len(before["inputs"]),
                "report input count differs")
        require(len(left["matches"]) == a[key]["matches"]
                and len(right["matches"]) == b[key]["matches"], "report and summary disagree")
        parity = compare(left, right)
        if (a[key]["fingerprint_payload_sha256"] != b[key]["fingerprint_payload_sha256"]
                or not parity["evidence_equal"] or parity["diagnostic_changes"]
                or parity["invariant_counter_changes"]):
            mismatches.append(dict(trial=key[0], batch=key[1], continuous=key[2], phase=key[3],
                                   payload_equal=a[key]["fingerprint_payload_sha256"]
                                   == b[key]["fingerprint_payload_sha256"],
                                   evidence_equal=parity["evidence_equal"],
                                   diagnostics_equal=not parity["diagnostic_changes"],
                                   counters_equal=not parity["invariant_counter_changes"]))
    result = dict(valid=not mismatches, passes=len(a), mismatches=mismatches,
                  before_executable_sha256=before["executable_sha256"],
                  after_executable_sha256=after["executable_sha256"],
                  note="Observed timings only; concurrency, thermal state and OS caches are not controlled.")
    if mismatches:
        return result

    def med(rows, profile, field):
        return median(row[field] for (_, batch, continuous, phase), row in rows.items()
                      if (batch, continuous) == profile and phase == "cold")

    def ratio(numerator, denominator):
        return numerator / denominator if denominator > 0 else None

    profiles = sorted({(k[1], k[2]) for k in a}, key=lambda p: (p[0] or 0, p[1]))
    result["profiles"] = []
    for profile in profiles:
        old_wall, new_wall = (med(rows, profile, "wall_seconds") for rows in (a, b))
        old_ordinary, new_ordinary = (med(rows, (None, False), "wall_seconds") for rows in (a, b))
        result["profiles"].append(dict(
            batch=profile[0], continuous=profile[1],
            before_wall_seconds=old_wall, after_wall_seconds=new_wall,
            observed_speedup=ratio(old_wall, new_wall),
            before_relative_to_ordinary=ratio(old_wall, old_ordinary),
            after_relative_to_ordinary=ratio(new_wall, new_ordinary),
            before_decode_seconds=med(a, profile, "decode_seconds"),
            after_decode_seconds=med(b, profile, "decode_seconds"),
            before_grid_spool_bytes=med(a, profile, "grid_spool_bytes"),
            after_grid_spool_bytes=med(b, profile, "grid_spool_bytes")))
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args(argv)
    try:
        result = compare_suites(args.baseline, args.candidate)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(2, f"Comparison refused: {error}\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(not result["valid"])


if __name__ == "__main__":
    raise SystemExit(main())
