"""Optional generated-only libav and sparse keyframe experiment.

Requires PyAV (tested with 19.1.0). Run as a separate process, never imported
by the scanner. All fixtures are short, zero-origin, constant-rate video.
The shortcut cannot reject a pair or populate a production cache.
"""
import argparse
from collections import Counter
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import tempfile
import time

from decoder_research import decode, encode, scenes, subset, tool_version


def packed(frame, width_bytes):
    plane = frame.planes[0]
    pixels = memoryview(plane)
    if plane.line_size < width_bytes:
        raise ValueError("unexpected stride")
    return b"".join(pixels[i*plane.line_size:i*plane.line_size+width_bytes]
                    for i in range(frame.height))


def read_native(path, *, keys=False, sketch=False):
    import av
    from av.video.reformatter import VideoReformatter, Interpolation

    start = time.perf_counter()
    result = []
    color, scale = VideoReformatter(), VideoReformatter()
    with av.open(str(path), options={"protocol_whitelist": "file"}) as container:
        stream = container.streams.video[0]
        stream.codec_context.thread_count = 1
        if keys:
            stream.codec_context.skip_frame = "NONKEY"
        bucket = -1
        for frame in container.decode(stream):
            # The lab sources start at zero. Never rebase a sparse stream
            # to its first returned keyframe.
            t = float(frame.pts * frame.time_base)
            if not math.isfinite(t) or t < 0 or (result and t <= result[-1][0]):
                raise ValueError("unexpected source timeline")
            if math.floor(t * 8) <= bucket:
                continue
            bucket = math.floor(t * 8)
            if sketch:
                tiny = scale.reformat(frame, width=8, height=8, format="gray",
                                      interpolation=Interpolation.AREA, threads=1)
                value = packed(tiny, 8)
            else:
                rgb = color.reformat(frame, format="rgb24", threads=1)
                grid = scale.reformat(rgb, width=64, height=64, format="rgb24",
                                      interpolation=Interpolation.AREA, threads=1)
                value = hashlib.sha256(packed(grid, 192)).digest()
            result.append((t, value))
    if not result:
        raise ValueError("no native frames")
    return result, time.perf_counter() - start


def orientations(data):
    for _ in range(4):
        yield data
        yield bytes(data[8*y + 7-x] for y in range(8) for x in range(8))
        data = bytes(data[8*(7-x) + y] for y in range(8) for x in range(8))


def retrieve(keys, samples):
    # Small exhaustive proposal test, fixed generated budget. Each source
    # time can vote once per offset, even for symmetric patterns.
    votes = Counter()
    for t, pixels in keys:
        if max(pixels) - min(pixels) < 32:
            continue
        variants = list(orientations(pixels))
        for q, query in samples:
            if any(sum(abs(a-b) for a, b in zip(v, query)) <= 64 * 8 for v in variants):
                votes[t - q] += 1
    return votes.most_common(4)


def run_case(root, gop):
    import av
    source = scenes(root / "source.mp4", 314, 36, gop, "1280:720")
    # Only the first window includes a keyframe on the eight-second grid.
    cases = []
    for name, offset in (("hit", 11.375), ("gap", 17.375)):
        query = encode(root / (name + ".mp4"), "-ss", offset, "-i", source, "-t", 5.25,
                       "-vf", "transpose=clock,scale=270:480", "-c:v", "libx264", "-threads", 2)
        cases.append((query, offset))
    cases.append((scenes(root / "other.mp4", 715, 6, gop, "640:360"), None))
    full, cli_time = decode(source)
    native, native_time = read_native(source)
    keys, key_time = read_native(source, keys=True, sketch=True)
    results = {}
    for path, expected in cases:
        begin = time.perf_counter()
        samples, _ = read_native(path, sketch=True)
        proposals = retrieve(keys, samples)
        elapsed = time.perf_counter() - begin
        checks = []
        for offset, votes in proposals:
            if not 0 <= offset <= 36 - 5.25:
                continue
            window = (offset, offset + 5.25)
            output, seek_time = decode(source, window)
            checks.append(dict(offset=offset, votes=votes, seconds=seek_time,
                               source_grids_exact=output == subset(full, [window])))
        results[path.stem] = dict(expected=expected, candidates=proposals,
                                  query_and_retrieval_seconds=elapsed, selective_checks=checks)
    return dict(gop=gop, pyav=av.__version__, libraries=av.library_versions,
                ffmpeg_grid_seconds=cli_time, native_grid_seconds=native_time,
                native_grid_equal=full == native, native_samples=len(native),
                native_pts_equal=[p for p, _ in full] == [p for p, _ in native],
                keyframes=len(keys), source_key_seconds=key_time, queries=results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 11))
    args = parser.parse_args()
    args.output_dir.mkdir(exist_ok=True, parents=True)
    out = Path(tempfile.mkdtemp(dir=args.output_dir, prefix="native-lab-"))
    print(out / "results.json", flush=True)
    result = dict(platform=platform.platform(), ffmpeg=tool_version("ffmpeg"), runs=[])
    for trial in range(1, args.repeat + 1):
        for gop in (24, 192):
            with tempfile.TemporaryDirectory() as work:
                row = run_case(Path(work), gop)
            result["runs"].append(dict(trial=trial, **row))
            tmp = out / "results.tmp"
            tmp.write_text(json.dumps(result, indent=2, allow_nan=False), encoding="utf-8")
            os.replace(tmp, out / "results.json")
            print(trial, gop, row["native_grid_equal"], flush=True)


if __name__ == "__main__":
    main()
