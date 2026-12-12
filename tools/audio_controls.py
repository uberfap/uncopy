#!/usr/bin/env python3
"""Generated acoustic positive and negative controls; no private media required."""
import argparse
from itertools import combinations
import json
import math
from pathlib import Path
import random
import struct
import subprocess
import tempfile
import wave

from audio_benchmark import basename, evaluate

RATE = 8000
N = RATE * 12
OFFSET = 2.560
DURATION = 3.0
POSITIVE = ("reference.wav", "excerpt.wav")
NAMES = (*POSITIVE, "independent.wav", "noise-a.wav", "noise-b.wav",
         "repeated-a.wav", "repeated-b.wav", "tone.wav", "silence.wav")


def wav(path, samples):
    with wave.open(str(path), "wb") as file:
        file.setnchannels(1)
        file.setsampwidth(2)
        file.setframerate(RATE)
        file.writeframes(struct.pack(f"<{len(samples)}h", *samples))


def tonal(seed, repeated=False):
    rng = random.Random(seed)
    count = 4 if repeated else N // 2000 + 1
    chords = [tuple(rng.randrange(lo, hi) for lo, hi in
                    ((180, 550), (700, 1250), (1500, 2800))) for _ in range(count)]
    amplitudes = (7000, 4600, 2600)
    return [int(sum(amp * math.sin(math.tau * freq * i / RATE)
                    for amp, freq in zip(amplitudes, chords[(i // 2000) % count])))
            for i in range(N)]


def noise(seed):
    rng = random.Random(seed)
    return [rng.randrange(-7000, 7001) for _ in range(N)]


def fixtures(directory):
    source = tonal(42)
    wav(directory / POSITIVE[0], source)
    start = round(OFFSET * RATE)
    stop = start + round(DURATION * RATE)
    wav(directory / POSITIVE[1], [int(x * 0.4) for x in source[start:stop]])
    wav(directory / "independent.wav", tonal(733))
    wav(directory / "noise-a.wav", noise(3))
    wav(directory / "noise-b.wav", noise(5))
    wav(directory / "repeated-a.wav", tonal(17, repeated=True))
    wav(directory / "repeated-b.wav", tonal(31, repeated=True))
    wav(directory / "tone.wav", [int(5000 * math.sin(math.tau * 440 * i / RATE))
                                 for i in range(N)])
    wav(directory / "silence.wav", [0] * N)


def summarize(report):
    result = evaluate(report, [(POSITIVE[0], POSITIVE[1], DURATION, OFFSET)])
    failed = {basename(issue["path"]) for issue in report["issues"]}
    positive = tuple(sorted(POSITIVE))
    expected = {tuple(sorted(pair)) for pair in combinations(NAMES, 2)}
    negative = expected - {positive}
    eligible = {pair for pair in negative if not failed.intersection(pair)}
    counts = {}
    for match in report["matches"]:
        pair = tuple(sorted((basename(match["left"]), basename(match["right"]))))
        if pair not in expected:
            raise ValueError("unexpected generated pair in report")
        if pair in eligible:
            counts[pair] = counts.get(pair, 0) + 1
    return {
        "schema_version": 1,
        "positive": result["cases"][0],
        "negative_pairs": len(negative),
        "eligible_negative_pairs": len(eligible),
        "negative_pairs_flagged": len(counts),
        "negative_candidates": sum(counts.values()),
        "negative_pair_flag_rate": len(counts) / len(eligible) if eligible else None,
        "flagged_pairs": [{"left": a, "right": b, "candidates": n}
                          for (a, b), n in sorted(counts.items())],
        "decoded_files": report["decoded_files"],
        "decode_issues": len(report["issues"]),
        "performance": report.get("performance"),
        "note": "Designed synthetic negative controls, not a population precision estimate.",
    }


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
    with tempfile.TemporaryDirectory(prefix="uncopy-controls-") as directory:
        root = Path(directory)
        media = root / "media"
        media.mkdir()
        fixtures(media)
        native = root / "native.json"
        scan = subprocess.run([str(exe), "find-audio", "--json-report", str(native),
                               str(media)], capture_output=True, timeout=180)
        if not native.exists():
            parser.error(f"scanner did not export JSON (exit {scan.returncode})")
        result = summarize(json.loads(native.read_text(encoding="utf-8")))
        result["scan_exit_code"] = scan.returncode
        rendered = json.dumps(result, indent=2, allow_nan=False)
        with args.output.open("x", encoding="utf-8") as file:
            file.write(rendered + "\n")
        print(rendered)
    # This gates fixture integrity and the known positive, not experimental
    # negative rates. Those are reported for comparing future thresholds.
    return int(scan.returncode != 0 or result["decoded_files"] != len(NAMES)
               or not result["positive"]["detected"] or result["decode_issues"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
