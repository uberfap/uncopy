"""Generate private temporary fixtures and stream validated cache measurements as CSV."""

import argparse
from pathlib import Path
import random
import subprocess
import tempfile


def texture(rng):
    # Independent 4x4 blocks keep distributed motion at all three raster sizes.
    rows = []
    for _ in range(32):
        row = bytes(pixel for _ in range(32) for pixel in [rng.randrange(32, 208)] * 4)
        rows.append(row * 4)
    return b"".join(rows)


def encode(path, frames):
    subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-f", "rawvideo", "-pixel_format",
         "gray", "-video_size", "128x128", "-framerate", "4", "-i", "pipe:0",
         "-threads", "1", "-c:v", "ffv1", str(path)],
        input=b"".join(frames), check=True, timeout=30,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    args = parser.parse_args()
    for seed in (42, 173):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            rng = random.Random(seed)
            query = [texture(rng) for _ in range(20)]
            controls = random.Random(seed + 1000)
            target = [texture(controls) for _ in range(152)]
            encode(root / "control.mkv", target[:24])
            for start in (27, 93):
                target[start:start + len(query)] = [
                    bytes(value + 12 for value in frame) for frame in query
                ]
            encode(root / "query.mkv", query)
            encode(root / "target.mkv", target)
            subprocess.run([str(args.executable.resolve()), str(root), str(seed)],
                           check=True, timeout=300)


if __name__ == "__main__":
    main()
