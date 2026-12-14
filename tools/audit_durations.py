"""Inspect stored visual-report durations and optionally probe one explicit file.

Does not scan media, use paths from the report as filesystem inputs, or modify
the report. The chosen source and report record are paired by the operator.
"""
import argparse
import gzip
import json
import math
from pathlib import Path
import subprocess

MAX_REPORT_BYTES = 512 * 1024 * 1024


def read_report(path):
    with path.open("rb") as source:
        compressed = source.read(2) == b"\x1f\x8b"
        source.seek(0)
        if compressed:
            with gzip.GzipFile(fileobj=source) as archive:
                payload = archive.read(MAX_REPORT_BYTES + 1)
        else:
            payload = source.read(MAX_REPORT_BYTES + 1)
    if len(payload) > MAX_REPORT_BYTES:
        raise ValueError("report exceeds 512 MiB decoded limit")
    report = json.loads(payload)
    if (not isinstance(report, dict) or report.get("schema_version") != 1
            or report.get("visual_evidence_only") is not True):
        raise ValueError("expected schema-1 visual evidence report")
    return report


def duration(value):
    if (isinstance(value, bool) or not isinstance(value, (int, float))
            or not math.isfinite(value) or value <= 0):
        raise ValueError("expected positive finite duration in seconds")
    return float(value)


def ranked_videos(report):
    records = report.get("videos")
    if not isinstance(records, list):
        raise ValueError("missing video records")
    result = []
    seen = set()
    for record in records:
        if not isinstance(record, dict):
            raise ValueError("invalid video record")
        path = record.get("path")
        if not isinstance(path, str) or not path or path in seen:
            raise ValueError("invalid or duplicate report path")
        seen.add(path)
        result.append((path, duration(record.get("duration_seconds"))))
    return sorted(result, key=lambda row: (-row[1], row[0]))


def clock(seconds):
    # Match the desktop's total-minutes:seconds.centiseconds display.
    ticks = math.floor(seconds * 100 + 0.5)
    return f"{ticks // 6000}:{(ticks % 6000) / 100:05.2f}"


def probe(media):
    media = media.resolve(strict=True)
    if not media.is_file():
        raise ValueError("explicit media input must be a regular file")
    result = subprocess.run(
        ["ffprobe", "-v", "error", "-protocol_whitelist", "file",
         "-show_entries", "format=duration,start_time:stream=index,codec_type,duration,start_time",
         "-of", "json", str(media)],
        capture_output=True, check=True, timeout=30,
    )
    return json.loads(result.stdout)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--limit", type=int, default=10)
    parser.add_argument("--media", type=Path, help="explicit local file to probe; never read report paths")
    parser.add_argument("--rank", type=int, default=1, help="manually selected duration-ranked record")
    args = parser.parse_args(argv)
    if not 1 <= args.limit <= 100 or args.rank < 1:
        parser.error("limit must be 1..100 and rank must be positive")
    try:
        report = read_report(args.report)
        records = ranked_videos(report)
        print(f"Report version: {report.get('uncopy_version', 'unknown')}")
        print(f"Videos: {len(records)}, known duration: {sum(s for _, s in records):.3f} seconds")
        for rank, (path, seconds) in enumerate(records[:args.limit], 1):
            # JSON quoting keeps unusual report path characters from producing
            # terminal control sequences or ambiguous record boundaries.
            print(f"{rank:3d}  {seconds:12.3f} s  {clock(seconds):>12s}  {json.dumps(path)}")
        if args.media is not None:
            if args.rank > len(records):
                raise ValueError("rank outside report")
            path, seconds = records[args.rank - 1]
            observed = probe(args.media)
            print(f"Manually paired report rank {args.rank}: {json.dumps(path)}")
            print("Identity is not independently verified.")
            print(f"Stored: {seconds:.6f} seconds; desktop label {clock(seconds)}")
            print("Fresh ffprobe metadata:")
            print(json.dumps(observed, indent=2))
            raw = observed.get("format", {}).get("duration")
            if raw is not None:
                actual = duration(float(raw))
                print(f"Stored minus container: {seconds - actual:+.6f} seconds")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Duration audit failed: {error}")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
