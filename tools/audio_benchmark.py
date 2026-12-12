#!/usr/bin/env python3
"""Local controlled acoustic benchmark. Only generated IDs and aggregates leave the temp directory."""
import argparse
import struct
import json
import math
import os
from pathlib import Path
import random
import subprocess
import tempfile
import time
import wave

MEDIA = {".mp4", ".mkv", ".mov", ".avi", ".webm", ".m4v", ".mpg", ".mpeg",
         ".ts", ".mts", ".m2ts", ".wmv", ".wav", ".mp3", ".flac", ".m4a",
         ".aac", ".ogg", ".opus", ".aiff", ".alac", ".wma"}
VARIANTS = ((1.5, 2.373), (3.0, 6.271), (6.0, 10.117))


def discover(roots):
    paths = set()
    for root in map(Path, roots):
        if root.is_file():
            paths.add(root.resolve())
        elif root.is_dir():
            for directory, _, names in os.walk(root, followlinks=False):
                for name in names:
                    path = Path(directory) / name
                    if path.suffix.lower() in MEDIA and not path.is_symlink():
                        paths.add(path.resolve())
        else:
            raise ValueError("An input root does not exist")
    return sorted(paths)


def run(args, timeout):
    return subprocess.run([str(x) for x in args], capture_output=True, timeout=timeout,
                          check=True)


def reference(path, dest, rng):
    probe = run(["ffprobe", "-v", "error", "-select_streams", "a:0",
                 "-show_entries", "stream=index:format=duration", "-of", "json", path], 30)
    info = json.loads(probe.stdout)
    if not info.get("streams"):
        raise ValueError("no audio")
    try:
        duration = float(info.get("format", {}).get("duration", 0))
    except (ValueError, TypeError):
        duration = 0
    start = rng.uniform(0, duration - 22) if math.isfinite(duration) and duration > 22 else 0
    run(["ffmpeg", "-nostdin", "-v", "error", "-xerror", "-ss", f"{start:.6f}",
         "-i", path, "-map", "0:a:0", "-vn", "-sn", "-dn", "-t", "20",
         "-ac", "1", "-ar", "8000", "-c:a", "pcm_s16le", dest], 90)
    with wave.open(str(dest), "rb") as wav:
        if wav.getnframes() / wav.getframerate() < 17:
            raise ValueError("short decoded audio")


def excerpt(source, target, duration, offset):
    run(["ffmpeg", "-nostdin", "-v", "error", "-xerror", "-ss", str(offset),
         "-i", source, "-t", str(duration), "-af", "volume=0.4",
         "-c:a", "aac", "-b:a", "32k", target], 60)


def basename(path):
    return path.replace(chr(92), "/").rsplit("/", 1)[-1]


def iou(start, duration, truth_start, truth_duration):
    overlap = max(0.0, min(start + duration, truth_start + truth_duration) -
                  max(start, truth_start))
    union = duration + truth_duration - overlap
    return overlap / union if union > 0 else 0.0


def evaluate(report, truths):
    if (report.get("schema_version") != 1 or report.get("audio_evidence_only") is not True
            or report.get("time_origin") != "decoded_pcm"):
        raise ValueError("unsupported acoustic report")
    grouped = {}
    for match in report["matches"]:
        a, b = basename(match["left"]), basename(match["right"])
        grouped.setdefault(tuple(sorted((a, b))), []).append(match)
    failed = {basename(issue["path"]) for issue in report["issues"]}
    results = []
    known_pairs = set()
    for ref, target, duration, offset in truths:
        pair = tuple(sorted((ref, target)))
        known_pairs.add(pair)
        candidates = grouped.get(pair, [])
        best = 0.0
        correct = 0
        for match in candidates:
            a, b = match["left_start_seconds"], match["right_start_seconds"]
            if basename(match["left"]) != ref:
                a, b = b, a
            length = match["duration_seconds"]
            if not all(math.isfinite(x) for x in (a, b, length)) or length <= 0:
                raise ValueError("invalid match interval")
            if abs(a - b - offset) <= 0.15:
                score = min(iou(a, length, offset, duration),
                            iou(b, length, 0, duration))
                best = max(best, score)
                correct += score >= 0.5
        results.append({"case": target, "duration_seconds": duration,
                        "decode_issue": ref in failed or target in failed,
                        "detected": best >= 0.5, "best_iou": round(best, 5),
                        "candidate_count": len(candidates), "aligned_candidates": correct})
    strata = {}
    for duration, _ in VARIANTS:
        rows = [r for r in results if r["duration_seconds"] == duration]
        detected = sum(r["detected"] and not r["decode_issue"] for r in rows)
        strata[str(duration)] = {"cases": len(rows), "detected": detected,
                                 "decode_issues": sum(r["decode_issue"] for r in rows),
                                 "recall": detected / len(rows) if rows else None}
    return {"strata": strata, "cases": results,
            "unlabeled_pair_candidates": sum(len(v) for k, v in grouped.items()
                                            if k not in known_pairs),
            "issues": len(report["issues"]),
            "performance": report.get("performance"),
            "metrics": {k: report[k] for k in ("decoded_files", "fingerprint_frames",
                        "indexed_landmarks", "suppressed_lookups", "suppressed_offsets",
                        "suppressed_hypotheses")}}


def signal_stats(raw):
    samples = [v for (v,) in struct.iter_unpack("<h", raw)]
    if not samples:
        return None
    rms = math.sqrt(sum(v * v for v in samples) / len(samples))
    windows = [samples[i:i + 1024] for i in range(0, len(samples) - 1023, 512)]
    energies = [sum(v * v for v in w) for w in windows]
    quiet = sum(e < 1024 * 32 * 32 for e in energies)
    return {"rms_pcm16": round(rms, 3),
            "zero_sample_fraction": round(samples.count(0) / len(samples), 5),
            "digital_silence": not any(samples),
            "quiet_windows": quiet,
            "quiet_windows_rms8": sum(e < 1024 * 8 * 8 for e in energies),
            "windows": len(windows)}


def diagnose(exe, fixtures, truths, summary):
    for (ref, target, duration, offset), row in zip(truths, summary["cases"]):
        try:
            # Preserve the scanner's alphabetical path order: excerpt before reference.
            probe = run([exe, "probe-audio", "--offset", offset,
                         fixtures / target, fixtures / ref], 60)
            trials = json.loads(probe.stdout)
            with wave.open(str(fixtures / ref), "rb") as wav:
                wav.setpos(round(offset * wav.getframerate()))
                source_pcm = wav.readframes(round(duration * wav.getframerate()))
            decoded = run(["ffmpeg", "-nostdin", "-v", "error", "-i", fixtures / target,
                           "-map", "0:a:0", "-ac", "1", "-ar", "8000", "-c:a", "pcm_s16le",
                           "-f", "s16le", "pipe:1"], 30).stdout
            row["diagnostics"] = {"reference_signal": signal_stats(source_pcm),
                                  "excerpt_signal": signal_stats(decoded), "offset_trials": trials}
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired, ValueError,
                wave.Error, EOFError, OSError):
            row["diagnostic_issue"] = True
        print(f"Diagnosed {row['case']}", flush=True)


def diagnostic_outcomes(truths, rows):
    """Classify controlled cases without attributing a unique cause to a miss."""
    counts = {}
    by_duration = {str(duration): {} for duration, _ in VARIANTS}
    for (_, _, duration, offset), row in zip(truths, rows, strict=True):
        diagnostics = row.get("diagnostics", {})
        trials = diagnostics.get("offset_trials", [])
        reference = diagnostics.get("reference_signal") or {}
        excerpt = diagnostics.get("excerpt_signal") or {}
        aligned_trials = []
        for trial in trials:
            for run in trial["runs"]:
                # The probe uses excerpt as left and reference as right.
                a, b = run["left_start_seconds"], run["right_start_seconds"]
                length = run["duration_seconds"]
                if (abs(b - a - offset) <= 0.15
                        and min(iou(a, length, 0, duration),
                                iou(b, length, offset, duration)) >= 0.5):
                    aligned_trials.append(trial)
                    break
        if row["decode_issue"]:
            outcome = "decode_issue"
        elif row["detected"]:
            outcome = "detected"
        elif not trials:
            outcome = "diagnostics_unavailable"
        elif reference.get("digital_silence") and excerpt.get("digital_silence"):
            outcome = "digital_silence"
        elif aligned_trials:
            outcome = "aligned_oracle_run"
        elif not any(t["jointly_informative"] for t in trials):
            outcome = "no_jointly_informative_windows"
        else:
            outcome = "no_aligned_oracle_run"
        row["diagnostic_outcome"] = outcome
        ranks = [t["pair_rank"] for t in aligned_trials if t["pair_rank"] is not None]
        row["aligned_oracle_best_pair_rank"] = min(ranks) if ranks else None
        row["aligned_oracle_max_votes"] = max(
            (t["landmark_votes"] for t in aligned_trials), default=None)
        counts[outcome] = counts.get(outcome, 0) + 1
        group = by_duration[str(duration)]
        group[outcome] = group.get(outcome, 0) + 1
    return {"counts": counts, "by_duration": by_duration}


def stratify_signal(rows):
    groups = {"non_silent": [], "digital_silence": [], "unknown": []}
    for row in rows:
        d = row.get("diagnostics", {})
        ref, excerpt = d.get("reference_signal"), d.get("excerpt_signal")
        if not ref or not excerpt:
            kind = "unknown"
        elif ref["digital_silence"] and excerpt["digital_silence"]:
            kind = "digital_silence"
        elif not ref["digital_silence"] and not excerpt["digital_silence"]:
            kind = "non_silent"
        else:
            # One-sided silence may indicate an encoding/fixture issue.
            kind = "unknown"
        groups[kind].append(row)
    result = {}
    for kind, group in groups.items():
        by_duration = {}
        for duration, _ in VARIANTS:
            cases = [r for r in group if r["duration_seconds"] == duration]
            detected = sum(r["detected"] and not r["decode_issue"] for r in cases)
            by_duration[str(duration)] = {"cases": len(cases), "detected": detected,
                                          "recall": detected / len(cases) if cases and kind == "non_silent" else None}
        detected = sum(r["detected"] and not r["decode_issue"] for r in group)
        result[kind] = {"cases": len(group), "detected": detected,
                        "recall": detected / len(group) if group and kind == "non_silent" else None,
                        "by_duration": by_duration}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--sources", type=int, default=12)
    parser.add_argument("--diagnostics", action="store_true", help="Probe known offsets and PCM energy without changing discovery")
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("paths", nargs="+")
    args = parser.parse_args()
    if not 1 <= args.sources <= 64:
        parser.error("--sources must be 1..64")
    if args.output.exists():
        parser.error("output already exists; choose a new filename")
    exe = args.uncopy.resolve()
    if not exe.is_file():
        parser.error("uncopy executable not found")
    paths = discover(args.paths)
    rng = random.Random(args.seed)
    rng.shuffle(paths)
    skipped = 0
    attempted = 0
    truths = []
    with tempfile.TemporaryDirectory(prefix="uncopy-audio-") as directory:
        root = Path(directory)
        fixtures = root / "fixtures"
        fixtures.mkdir()
        count = 0
        for path in paths:
            if count == args.sources:
                break
            attempted += 1
            ref = fixtures / f"ref-{count:03d}.wav"
            generated = [ref]
            try:
                reference(path, ref, rng)
                local_truth = []
                for i, (duration, offset) in enumerate(VARIANTS):
                    target = fixtures / f"excerpt-{count:03d}-{i}.m4a"
                    generated.append(target)
                    excerpt(ref, target, duration, offset)
                    local_truth.append((ref.name, target.name, duration, offset))
            except (subprocess.CalledProcessError, subprocess.TimeoutExpired, ValueError,
                    wave.Error, EOFError):
                skipped += 1
                for file in generated:
                    file.unlink(missing_ok=True)
                continue
            truths.extend(local_truth)
            count += 1
            print(f"Prepared {count}/{args.sources} sources ({skipped} skipped)", flush=True)
        if not truths:
            parser.error("no source could supply 17 seconds of decoded audio")
        native = root / "native.json"
        started = time.monotonic()
        result = subprocess.run([str(exe), "find-audio", "--json-report", str(native),
                                 str(fixtures)], capture_output=True, timeout=600)
        elapsed = time.monotonic() - started
        if not native.exists():
            parser.error(f"scanner did not export JSON (exit {result.returncode})")
        report = json.loads(native.read_text(encoding="utf-8"))
        summary = evaluate(report, truths)
        if args.diagnostics:
            diagnose(exe, fixtures, truths, summary)
            summary["signal_strata"] = stratify_signal(summary["cases"])
            summary["diagnostic_outcomes"] = diagnostic_outcomes(truths, summary["cases"])
        summary.update({"schema_version": 1, "uncopy_version": report["uncopy_version"],
                        "seed": args.seed, "requested_sources": args.sources,
                        "eligible_paths": len(paths), "attempted_sources": attempted,
                        "prepared_sources": count, "skipped_sources": skipped,
                        "scan_elapsed_seconds": elapsed, "scan_exit_code": result.returncode,
                        "note": "Controlled excerpts from natural audio; cross-pair candidates are unlabeled, not false positives."})
        with args.output.open("x", encoding="utf-8") as file:
            json.dump(summary, file, indent=2, allow_nan=False)
            file.write("\n")
        print(json.dumps({k: v for k, v in summary.items() if k != "cases"}, indent=2))
    return int(result.returncode != 0 or count != args.sources)


if __name__ == "__main__":
    raise SystemExit(main())
