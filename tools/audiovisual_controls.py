#!/usr/bin/env python3
"""Generated end-to-end video/audio independence controls."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

from audio_controls import tonal, wav
from audiovisual_evidence import associate


def run(args):
    subprocess.run([str(x) for x in args], check=True, timeout=180, capture_output=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    args = parser.parse_args()
    exe = args.uncopy.resolve()
    with tempfile.TemporaryDirectory(prefix="uncopy-av-") as directory:
        root = Path(directory)
        media = root / "media"
        media.mkdir()
        wav(root / "sound-a.wav", tonal(42))
        wav(root / "sound-c.wav", tonal(733))
        run(["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
             "testsrc2=size=128x96:rate=8:duration=12", "-i", root / "sound-a.wav",
             "-map", "0:v", "-map", "1:a", "-c:v", "mpeg4", "-q:v", "3",
             "-c:a", "pcm_s16le", media / "a.mkv"])
        shutil.copyfile(media / "a.mkv", media / "b.mkv")
        run(["ffmpeg", "-nostdin", "-v", "error", "-i", media / "a.mkv",
             "-i", root / "sound-c.wav", "-map", "0:v", "-map", "1:a",
             "-c:v", "copy", "-c:a", "pcm_s16le", media / "c.mkv"])
        run(["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
             "color=black:size=128x96:rate=8:duration=12", "-i", root / "sound-a.wav",
             "-map", "0:v", "-map", "1:a", "-c:v", "mpeg4", "-q:v", "3",
             "-c:a", "pcm_s16le", media / "d.mkv"])
        vp, ap = root / "visual.json", root / "audio.json"
        run([exe, "find-excerpts", "--no-progress", "--summary", "--json-report", vp, media])
        run([exe, "find-audio", "--no-progress", "--json-report", ap, media])
        visual, audio = (json.loads(p.read_text(encoding="utf-8")) for p in (vp, ap))
        if visual["issues"] or audio["issues"]:
            raise RuntimeError("generated fixture decode issue")
        result = associate(visual, audio)
        # Compare actual file pairs, not aggregate counts. No origin assumptions.
        statuses = {}
        for pair in result["pairs"]:
            if pair["visual_match_indices"]:
                item = visual["matches"][pair["visual_match_indices"][0]]
            else:
                item = audio["matches"][pair["audio_match_indices"][0]]
            key = tuple(sorted((Path(item["left"]).name, Path(item["right"]).name)))
            statuses[key] = pair["status"]
        expected = {("a.mkv", "b.mkv"): "both",
                    ("a.mkv", "c.mkv"): "visual_only",
                    ("a.mkv", "d.mkv"): "audio_only"}
        for pair, status in expected.items():
            if statuses.get(pair) != status:
                raise RuntimeError(f"expected {pair}: {status}; got {statuses}")
        print(json.dumps(result["pair_counts"], sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
