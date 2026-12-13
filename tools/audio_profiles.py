#!/usr/bin/env python3
"""Compare acoustic search profiles on identical generated fixtures, without private media."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile

from audio_benchmark import evaluate, excerpt
from audio_compare import compare
from audio_controls import NAMES, RATE, fixtures, summarize, tonal, wav

PROFILES = {
    "baseline": [],
    "parallel": ["--verify-workers", "4"],
    "signal_aware": ["--signal-aware"],
    "frequent_keys": ["--recover-frequent-keys"],
    "consolidated": ["--consolidate"],
    "combined": ["--signal-aware", "--recover-frequent-keys", "--consolidate",
                 "--verify-workers", "4"],
}


def challenge_fixtures(directory):
    truths = []
    for i, duration in enumerate((1.5, 3.0, 6.0)):
        for mode in ("aac", "interrupted"):
            source = directory / f"ref-{i}-{mode}.wav"
            target = directory / f"excerpt-{i}-{mode}.{ 'm4a' if mode == 'aac' else 'wav'}"
            samples = tonal(1000 + i * 2 + int(mode == "interrupted"))
            wav(source, samples)
            offset = 2.373 if mode == "aac" else 2.560
            if mode == "aac":
                excerpt(source, target, duration, offset)
            else:
                start = round(offset * RATE)
                stop = start + round(duration * RATE)
                # Independent gaps at the target, with 64 ms hop-aligned
                # muting. Keep the overall time map unchanged.
                cut = [int(x * 0.4) for x in samples[start:stop]]
                for p in range(2560, len(cut) - 1024, 6144):
                    cut[p:p + 2048] = [0] * 2048
                wav(target, cut)
            truths.append((source.name, target.name, duration, offset))
    return truths


def scan(exe, directory, output, cache, flags):
    result = subprocess.run(
        [str(exe), "find-audio", "--no-progress", "--workers", "4",
         "--cache-dir", str(cache), "--fast-cache", "--json-report", str(output),
         *flags, str(directory)], capture_output=True, timeout=180)
    if result.returncode or not output.exists():
        raise RuntimeError(f"generated scan failed (exit {result.returncode}): "
                           + result.stderr.decode(errors="replace")[-2000:])
    report = json.loads(output.read_text(encoding="utf-8"))
    if report["issues"]:
        raise RuntimeError("generated scan contains decode issues")
    return report


def run_profiles(exe, directory, root, expected_files, summarize_report):
    cache = root / "cache"
    prime = scan(exe, directory, root / "prime.json", cache, [])
    reports = {}
    raw = {}
    for name, flags in PROFILES.items():
        native = scan(exe, directory, root / f"{name}.json", cache, flags)
        if native["decoded_files"] != expected_files:
            raise RuntimeError("unexpected generated file count")
        if (native["cache"]["inventory_hits"] != expected_files
                or native["cache"]["decode_attempts"] != 0
                or native["cache"]["source_hashes"] != 0):
            raise RuntimeError("expected fully warm generated cache")
        raw[name] = native
        reports[name] = summarize_report(native)
        reports[name]["matching"] = native.get("matching")
        reports[name]["performance"] = native.get("performance")
        reports[name]["candidate_count"] = len(native["matches"])
    equality = {
        "cold_warm": compare(prime, raw["baseline"])["evidence_equal"],
        "serial_parallel": compare(raw["baseline"], raw["parallel"])["evidence_equal"],
    }
    if not all(equality.values()):
        raise RuntimeError("evidence changed across cache or verification workers")
    return {"profiles": reports, "exact_equality": equality}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    if args.output.exists():
        parser.error("output already exists")
    exe = args.uncopy.resolve()
    if not exe.is_file():
        parser.error("uncopy executable not found")
    with tempfile.TemporaryDirectory(prefix="uncopy-profiles-") as directory:
        root = Path(directory)
        controls = root / "controls"
        controls.mkdir()
        control_media = controls / "media"
        control_media.mkdir()
        fixtures(control_media)
        control_result = run_profiles(exe, control_media, controls, len(NAMES), summarize)
        challenges = root / "challenges"
        challenges.mkdir()
        challenge_media = challenges / "media"
        challenge_media.mkdir()
        truths = challenge_fixtures(challenge_media)
        challenge_result = run_profiles(
            exe, challenge_media, challenges, 2 * len(truths),
            lambda native: evaluate(native, truths))
        result = {
            "schema_version": 1,
            "controls": control_result,
            "challenging_excerpts": challenge_result,
            "note": "Synthetic controls and designed excerpts; experimental profile "
                    "recall and negatives are observational, not natural-media precision.",
        }
        rendered = json.dumps(result, indent=2, allow_nan=False)
        with args.output.open("x", encoding="utf-8") as file:
            file.write(rendered + "\n")
        # Keep CI output concise while retaining the complete JSON artifact.
        for name in PROFILES:
            c = control_result["profiles"][name]
            q = challenge_result["profiles"][name]
            print(f"{name}: control positive={c['positive']['detected']}, "
                  f"negative pairs={c['negative_pairs_flagged']}/{c['negative_pairs']}, "
                  f"challenge recall={sum(row['detected'] for row in q['cases'])}/{len(truths)}, "
                  f"challenge candidates={q['candidate_count']}")
        baseline = control_result["profiles"]["baseline"]
        return int(not baseline["positive"]["detected"]
                   or baseline["negative_pairs_flagged"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
