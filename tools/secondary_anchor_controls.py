#!/usr/bin/env python3
"""Generated nonmusical two-band test signals for find-audio --secondary-anchors.

All files are temporary. Tests EQ rank inversion, one-band and unrelated
controls, both path orders, and unchanged baseline plus cold/warm parity.
"""
import argparse
import array
import json
import math
from pathlib import Path
import random
import shutil
import subprocess
import sys
import tempfile
import wave

RATE = 8000
OFFSET = 4.373
DURATION = 5.25


def source(path, low_seed, high_seed):
    low, high = random.Random(low_seed), random.Random(high_seed)
    phases = [0.0, 0.0]
    samples = array.array("h")
    for pos in range(RATE * 16):
        if pos % 1664 == 0:
            freqs = (low.randrange(24, 64) * RATE / 1024, high.randrange(242, 395) * RATE / 1024)
        for k, freq in enumerate(freqs):
            phases[k] = (phases[k] + math.tau * freq / RATE) % math.tau
        samples.append(round(10000 * math.sin(phases[0]) + 4500 * math.sin(phases[1])))
    if sys.byteorder != "little":
        samples.byteswap()
    with wave.open(str(path), "wb") as w:
        w.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
        w.writeframes(samples.tobytes())


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-y", *map(str, args)], check=True, timeout=30)


def cut(src, dest, encoded):
    ffmpeg("-ss", OFFSET, "-i", src, "-t", DURATION, "-af", "treble=g=12:f=1200:t=q:w=0.707,volume=0.45",
           "-c:a", "aac" if encoded else "pcm_s16le", *(["-b:a", "32k"] if encoded else []), dest)


def scan(exe, paths, report, extra):
    subprocess.run([exe, "find-audio", "--no-progress", "--json-report", str(report), *extra,
                    *map(str, paths)], check=True, capture_output=True, timeout=90)
    result = json.loads(report.read_text())
    assert result["audio_evidence_only"] and result["time_origin"] == "decoded_pcm" and not result["issues"]
    return result


def normalized(rows, reference, excerpt):
    # Rust canonicalize() can report Windows verbatim (\\\\?\\) paths that
    # differ lexically from the paths supplied to the CLI. Check file
    # identity on both sides, rather than silently treating any other
    # spelling of the reference as the excerpt.
    hits = []
    for row in rows:
        left, right = Path(row["left"]), Path(row["right"])
        a, b = row["left_start_seconds"], row["right_start_seconds"]
        if left.samefile(reference) and right.samefile(excerpt):
            hits.append((a, b, row["duration_seconds"]))
        elif left.samefile(excerpt) and right.samefile(reference):
            hits.append((b, a, row["duration_seconds"]))
        else:
            raise AssertionError(("unexpected match endpoints", row))
    return hits


def check_path_normalization(root):
    reference, excerpt = root / "identity-reference", root / "identity-excerpt"
    reference.touch()
    excerpt.touch()
    nested = root / "nested"
    nested.mkdir()
    alias = nested / ".." / reference.name
    aliases = [alias]
    if sys.platform == "win32":
        # Exercise the actual spelling emitted by std::fs::canonicalize.
        aliases.append(Path("\\\\?\\" + str(reference.absolute())))
    for alias in aliases:
        for left, right, a, b in [(alias, excerpt, OFFSET, 0.0),
                                  (excerpt, alias, 0.0, OFFSET)]:
            row = dict(left=str(left), right=str(right), left_start_seconds=a,
                       right_start_seconds=b, duration_seconds=DURATION)
            assert normalized([row], reference, excerpt) == [(OFFSET, 0.0, DURATION)]
    wrong = root / "identity-unrelated"
    wrong.touch()
    row = dict(left=str(reference), right=str(wrong), left_start_seconds=OFFSET,
               right_start_seconds=0.0, duration_seconds=DURATION)
    try:
        normalized([row], reference, excerpt)
    except AssertionError:
        pass
    else:
        raise AssertionError("unrelated endpoint accepted")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    exe = str(parser.parse_args().uncopy.resolve(strict=True))
    summary = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        check_path_normalization(root)
        reference = root / "reference.wav"
        source(reference, 17, 81)
        for label, lo, hi, encoded, positive in [
            ("equalized", 17, 81, False, True), ("equalized_aac", 17, 81, True, True),
            ("shared_low_only", 17, 93, True, False), ("unrelated", 43, 62, False, False),
        ]:
            parent = root / (label + ".wav")
            source(parent, lo, hi)
            ext = ".m4a" if encoded else ".wav"
            early, late = root / ("a" + ext), root / ("z" + ext)
            cut(parent, early, encoded)
            shutil.copyfile(early, late)
            for i, other in enumerate([early, late]):
                cache = root / f"cache-{label}-{i}"
                flags = ["--cache-dir", str(cache)]
                base = scan(exe, [reference, other], root / f"base-{label}-{i}.json", flags)
                opt = scan(exe, [reference, other], root / f"opt-{label}-{i}.json", [*flags, "--secondary-anchors"])
                assert not base["matches"], (label, base["matches"])
                assert "secondary_anchors" not in base
                assert opt["cache"]["decode_attempts"] == 0 and opt["cache"]["hits"] == 2, opt["cache"]
                assert base["indexed_landmarks"] == opt["indexed_landmarks"]
                hits = normalized(opt["matches"], reference, other)
                if positive:
                    assert hits and all(abs(ref - query - OFFSET) <= 0.15 and length >= 0.8 * DURATION
                                        for ref, query, length in hits), (label, hits)
                else:
                    assert not hits, (label, hits)
                stats = opt["secondary_anchors"]
                assert stats["verified_hypotheses"] <= 2 and stats["overlap_frames"] <= 524288
                assert stats["peak_offsets"] <= 8192 and stats["posting_visits"] <= 262144
                summary.append({"case": label, "excerpt_first": not i, "baseline_matches":len(base["matches"]),
                                "recovered":hits, **stats})
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
