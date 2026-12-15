"""Generated-only packet retrieval and selective decoding lab for issue #61.

No private media input and no production discovery hooks. Timings include
process startup. Each 36 s fixture has a zero origin and 24 fps. Window
comparisons use source timestamps and the actual RGB bytes in every bucket.
"""
import argparse
from collections import Counter
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import random
import re
from statistics import median
import subprocess
import tempfile
import time

from decoder_benchmark import fingerprint, tool_version
from decoder_fixtures import encode


FPS = 24
DURATION = 36
GRID = 64 * 64 * 3
SELECT = r"select=isnan(prev_selected_t)+gt(floor(t*8)\,floor(prev_selected_t*8))"
RGB = "format=rgb24,scale=64:64:flags=area"
WINDOWS = [(11.375, 16.625), (26.25, 31.5), (1.125, 6.375), (19.5, 24.75)]


def timed(command):
    start = time.perf_counter()
    result = subprocess.run(list(map(str, command)), stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=180, check=False)
    if result.returncode:
        raise RuntimeError(result.stderr.decode(errors="replace")[-1500:])
    return result, time.perf_counter() - start


def scenes(path, seed, seconds, gop, size, square_pixels=False):
    # Repeated three-frame scenes give 8 unique temporal anchors per second.
    rng = random.Random(seed)
    raw = path.with_suffix(".rgb")
    with raw.open("xb") as file:
        for _ in range(seconds * 8):
            cells = [bytes(rng.randrange(24, 232) for _ in range(3)) for _ in range(48)]
            image = b"".join(cells[(y // 8) * 8 + x // 8] for y in range(48) for x in range(64))
            file.write(image * 3)
    filter_graph = "scale=" + size + ":flags=bilinear" + (",setsar=1" if square_pixels else "")
    encode(path, "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", "64x48",
           "-framerate", FPS, "-i", raw, "-vf", filter_graph,
           "-pix_fmt", "yuv420p", "-c:v", "libx264", "-threads", 2, "-preset", "veryfast",
           "-bf", 3, "-g", gop, "-sc_threshold", 0)
    return path


def fixtures(root, gop, size):
    source = scenes(root / "source.mp4", 314, DURATION, gop, size)
    # Different mux and a new audio track. Packet equality cannot settle retention.
    mux = encode(root / "remux.mkv", "-i", source, "-f", "lavfi", "-i",
                 "sine=frequency=375:duration=36", "-map", "0:v", "-map", "1:a",
                 "-c:v", "copy", "-c:a", "pcm_s16le")
    copy = encode(root / "copy.mp4", "-ss", 8, "-i", source, "-t", 6, "-c:v", "copy")
    turn = encode(root / "turn.mp4", "-ss", WINDOWS[0][0], "-i", source, "-t", 5.25,
                  "-vf", "transpose=clock,scale=270:480", "-c:v", "libx264", "-threads", 2)
    other = scenes(root / "other.mp4", 715, 6, gop, size)
    static = encode(root / "static.mp4", "-f", "lavfi", "-i",
                    "color=black:s=320x240:r=24:d=6", "-c:v", "libx264", "-threads", 2)
    return [source, mux, copy, turn, other, static]


def packets(path):
    result, elapsed = timed(["ffprobe", "-v", "error", "-protocol_whitelist", "file",
                             "-select_streams", "V:0", "-show_packets", "-show_data_hash", "sha256",
                             "-show_entries", "packet=pts_time,flags,data_hash", "-of", "json", path])
    rows = json.loads(result.stdout)["packets"]
    if not 4 <= len(rows) <= FPS * (DURATION + 1):
        raise ValueError("unexpected generated packet count")
    return rows, elapsed


def anchors(rows):
    # Hash in packet order (which can differ from presentation order).
    # Suppress ambiguous keys on either side to avoid quadratic joins.
    keys = [tuple(r["data_hash"] for r in rows[i:i+4]) for i in range(len(rows) - 3)]
    counts = Counter(keys)
    return {key: float(row["pts_time"]) for key, row in zip(keys, rows) if counts[key] == 1}


def propose(source, query):
    offsets = Counter(round(source[key] - pts, 3) for key, pts in query.items() if key in source)
    if not offsets:
        return None
    offset, votes = offsets.most_common(1)[0]
    if votes < 4 or sum(count == votes for count in offsets.values()) > 1:
        return None
    return dict(source_minus_query=offset, votes=votes)


def plan(windows, keys):
    """Merge overlapping dependency ranges for these closed-GOP controls."""
    merged = []
    for start, end in sorted(windows):
        key = max(t for t in keys if t <= start)
        if merged and key <= merged[-1][1]:
            merged[-1][1] = max(end, merged[-1][1])
        else:
            merged.append([start, end])
    return merged


def decode(path, window=None, options=(), rgb=RGB, null=False):
    cmd = ["ffmpeg", "-nostdin", "-hide_banner", "-nostats", "-v", "info", "-xerror",
           "-filter_threads", "1", "-threads", "1", *options, "-protocol_whitelist", "file"]
    chain = []
    if window:
        start, end = window
        cmd += ["-copyts", "-ss", str(start)]
        chain.append(f"trim=start={start}:end={end}")
    else:
        chain.append("setpts=PTS-STARTPTS")
    cmd += ["-i", path, "-map", "0:V:0", "-an", "-sn", "-dn"]
    if null:
        _, elapsed = timed(cmd + ["-fps_mode", "passthrough", "-threads", "1", "-f", "null", "-"])
        return [], elapsed
    chain += [SELECT, rgb, "showinfo=checksum=0"]
    result, elapsed = timed(cmd + ["-vf", ",".join(chain), "-fps_mode", "passthrough",
                                   "-threads", "1", "-f", "rawvideo", "pipe:1"])
    times = [float(t) for t in re.findall(rb"showinfo[^\n]*\bn:\s*\d+[^\n]*?pts_time:\s*(\S+)",
                                          result.stderr)]
    if not times or len(times) * GRID != len(result.stdout) or not all(map(math.isfinite, times)):
        raise ValueError("incomplete timestamp/grid pairing")
    if any(b <= a for a, b in zip(times, times[1:])):
        raise ValueError("non-monotone decoded times")
    data = memoryview(result.stdout)
    return [(t, hashlib.sha256(data[i*GRID:(i+1)*GRID]).digest()) for i, t in enumerate(times)], elapsed


def subset(samples, windows):
    return [s for s in samples if any(lo <= s[0] < hi for lo, hi in windows)]


def visual(exe, files, root):
    report = root / "visual.json"
    _, elapsed = timed([exe, "find-excerpts", "--sampling", "dense", "--jobs", 2,
                        "--no-progress", "--summary", "--json-report", report, *files])
    data = json.loads(report.read_bytes())
    if data["issues"] or data["partial_videos"] or len(data["videos"]) != len(files):
        raise ValueError("exhaustive control incomplete")
    offsets = {p.stem: [] for p in files[1:]}
    for match in data["matches"]:
        a, b = [Path(match[field]).stem for field in ("left", "right")]
        points = match["aligned_positions"]
        if "source" in (a, b) and points and points[-1][0] - points[0][0] >= 3:
            offsets[b if a == "source" else a].append(
                median(x-y if a == "source" else y-x for x, y in points))
    return offsets, elapsed


def experiment(exe, root, gop, size):
    files = fixtures(root, gop, size)
    source = files[0]
    offsets, visual_seconds = visual(exe, files, root)
    start = time.perf_counter()
    rows, probe = packets(source)
    keys = sorted(float(p["pts_time"]) for p in rows if "K" in p["flags"])
    index = anchors(rows)
    source_cost = time.perf_counter() - start
    retrieval = {}
    truth = {"remux": 0, "copy": 8, "turn": WINDOWS[0][0], "other": None, "static": None}
    for path in files[1:]:
        start = time.perf_counter()
        query, _ = packets(path)
        hypothesis = propose(index, anchors(query))
        name = path.stem
        retrieval[name] = dict(expected=truth[name], packet_candidate=hypothesis,
                               query_seconds=time.perf_counter() - start, exhaustive_offsets=offsets[name])
    full, full_time = decode(source)
    if len(full) != DURATION * 8:
        raise ValueError("exhaustive control did not cover all buckets")
    _, null_time = decode(source, null=True)
    profiles = {}
    for name, options, rgb in [
        ("threads4", ["-threads", 4], RGB),
        ("slice4", ["-thread_type", "slice", "-threads", 4], RGB),
        ("discard_nonreference", ["-skip_frame", "noref"], RGB),
        ("skip_loop_filter", ["-skip_loop_filter", "all"], RGB),
        ("scale_first", [], "scale=64:64:flags=area,format=rgb24"),
    ]:
        samples, seconds = decode(source, options=options, rgb=rgb)
        profiles[name] = dict(seconds=seconds, samples=len(samples), exact=samples == full,
                              timestamps_equal=[s[0] for s in samples] == [s[0] for s in full])
    seeks = []
    for count in (1, 2, 4):
        windows = WINDOWS[:count]
        runs = plan(windows, keys)
        decoded, elapsed = [], 0
        for window in runs:
            frames, seconds = decode(source, window)
            decoded.extend(frames)
            elapsed += seconds
        expected, actual = subset(full, windows), subset(decoded, windows)
        seeks.append(dict(windows=count, processes=len(runs), seconds=elapsed,
                          with_source_index_seconds=elapsed + source_cost,
                          expected=len(expected), returned=len(actual), exact=actual == expected))
    return dict(gop=gop, size=size, exhaustive_cli_seconds=visual_seconds,
                full_grid_seconds=full_time, decode_to_null_seconds=null_time,
                source_probe_seconds=probe, source_index_seconds=source_cost,
                packets=len(rows), keyframes=len(keys), retrieval=retrieval,
                profiles=profiles, seeks=seeks)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 11))
    args = parser.parse_args()
    exe = args.uncopy.resolve(strict=True)
    args.output_dir.mkdir(exist_ok=True, parents=True)
    out = Path(tempfile.mkdtemp(dir=args.output_dir, prefix="packet-lab-"))
    print(out / "results.json", flush=True)
    results = dict(executable_sha256=fingerprint(exe), platform=platform.platform(),
                   ffmpeg=tool_version("ffmpeg"), ffprobe=tool_version("ffprobe"), runs=[])
    for trial in range(1, args.repeat + 1):
        for size in ("640:360", "1280:720"):
            for gop in (24, 192):
                with tempfile.TemporaryDirectory() as work:
                    row = experiment(exe, Path(work), gop, size)
                results["runs"].append(dict(trial=trial, **row))
                if fingerprint(exe) != results["executable_sha256"]:
                    raise ValueError("executable changed")
                tmp = out / "results.tmp"
                tmp.write_text(json.dumps(results, indent=2, allow_nan=False), encoding="utf-8")
                os.replace(tmp, out / "results.json")
                print(trial, size, gop, [s["exact"] for s in row["seeks"]], flush=True)


if __name__ == "__main__":
    main()
