"""Generated-only audio-assisted sparse visual discovery.

Audio offsets propose windows, never visual evidence or retention advice.
The fixture WAVs and videos have deliberately aligned zero origins. No
assumption about arbitrary media stream origins is made here.
"""
import argparse
import json
import math
from pathlib import Path
import tempfile
import time

from audio_controls import RATE, tonal, wav
from decoder_benchmark import tool_version
from decoder_progressive import (
    DURATION, HZ, describe, exact_range, fixtures, grid_identity,
    propose, read_grids, verify,
)
from decoder_research import timed

MAX_AUDIO_PEAKS = 2
AUDIO_TICK_PADDING = 1


def audio_offsets(report, lengths, source_count):
    """Bounded proposals in the generated zero-origin fixture coordinate system."""
    if (report.get("schema_version") != 1
            or report.get("audio_evidence_only") is not True
            or report.get("time_origin") != "decoded_pcm"
            or report.get("issues")):
        raise ValueError("invalid or incomplete acoustic report")
    ranked = {name: {} for name in lengths}
    for match in report["matches"]:
        left = Path(match["left"]).stem
        right = Path(match["right"]).stem
        if left == "source" and right in lengths:
            query = right
            start, end = match["left_start_seconds"], match["right_start_seconds"]
        elif right == "source" and left in lengths:
            query = left
            start, end = match["right_start_seconds"], match["left_start_seconds"]
        else:
            continue
        duration = match["duration_seconds"]
        if not all(math.isfinite(x) for x in (start, end, duration)) or min(start, end) < 0 or duration <= 0:
            raise ValueError("invalid acoustic interval")
        offset = round((start - end) * HZ)
        if offset < -AUDIO_TICK_PADDING or offset + lengths[query] > source_count + AUDIO_TICK_PADDING:
            continue
        ranked[query][offset] = max(duration, ranked[query].get(offset, 0))
    result = {}
    for query, peaks in ranked.items():
        best = sorted(peaks, key=lambda offset: (-peaks[offset], offset))[:MAX_AUDIO_PEAKS]
        result[query] = sorted({offset + delta for offset in best
                               for delta in range(-AUDIO_TICK_PADDING, AUDIO_TICK_PADDING + 1)
                               if 0 <= offset + delta <= source_count - lengths[query]})
    return result


def candidate_union(visual, offsets):
    """Deduplicate candidates, preserving every existing visual proposal."""
    result = {}
    for row in visual:
        key = (row["offset"], row["rotation"])
        result[key] = dict(offset=key[0], rotation=key[1], visual=True, audio=False)
    for offset in offsets:
        for rotation in range(4):
            key = (offset, rotation)
            if key not in result:
                result[key] = dict(offset=offset, rotation=rotation, visual=False, audio=True)
            else:
                result[key]["audio"] = True
    return list(result.values())


def soundtracks(root, queries):
    root.mkdir()
    # Existing acoustic controls generate twelve seconds of distinctive
    # nonrepeating chords. Concatenate three independently seeded sections.
    signal = tonal(42) + tonal(43) + tonal(44)
    if len(signal) != RATE * DURATION:
        raise ValueError("unexpected source audio duration")
    wav(root / "source.wav", signal)
    names = {"source"}
    for name, _, expected, length in queries:
        if name == "cropped":
            # No audio stream in this generated control.
            continue
        count = length * RATE // HZ
        if name == "static":
            samples = [0] * count
        else:
            # The unrelated visual clip deliberately shares the source
            # soundtrack. This must not establish visual equivalence.
            offset = 144 if name == "unrelated" else expected
            if offset is None:
                raise ValueError("missing fixture audio offset")
            start = offset * RATE // HZ
            samples = [int(x * 0.4) for x in signal[start:start + count]]
        if len(samples) != count:
            raise ValueError("incomplete soundtrack")
        wav(root / (name + ".wav"), samples)
        names.add(name)
    return names


def experiment(exe, root):
    video = root / "video"
    video.mkdir()
    source, queries = fixtures(video, 192, "640:360")
    count = DURATION * HZ
    dense, dense_seconds = read_grids(source)
    if not exact_range(dense, 0, count):
        raise ValueError("incomplete dense source reference")
    dense_hash = {t: grid_identity(sample) for t, sample in dense}
    started = time.perf_counter()
    dense_features = describe(dense)
    dense_feature_seconds = time.perf_counter() - started
    sparse, keyframe_seconds = read_grids(source, "nokey")
    started = time.perf_counter()
    sparse_features = describe(sparse)
    keyframe_feature_seconds = time.perf_counter() - started

    audio_dir = root / "audio"
    names = soundtracks(audio_dir, queries)
    audio_path = root / "audio.json"
    _, acoustic_seconds = timed([exe, "find-audio", "--no-progress",
                                 "--json-report", audio_path, audio_dir])
    report = json.loads(audio_path.read_bytes())
    if report["decoded_files"] != len(names):
        raise ValueError("acoustic control did not decode every fixture")
    offsets = audio_offsets(report, {name: length for name, _, _, length in queries}, count)

    rows = []
    query_seconds = dense_proposal_seconds = sparse_proposal_seconds = 0.0
    replay_cache = {}
    for name, path, expected, length in queries:
        grids, elapsed = read_grids(path)
        if not exact_range(grids, 0, length):
            raise ValueError("incomplete query")
        started = time.perf_counter()
        features = describe(grids)
        query_seconds += elapsed + time.perf_counter() - started
        started = time.perf_counter()
        baseline = propose(dense_features, features, count)
        baseline = [c for c in baseline if verify(dense_features, features, c)]
        dense_proposal_seconds += time.perf_counter() - started
        started = time.perf_counter()
        visual = propose(sparse_features, features, count)
        candidates = candidate_union(visual, offsets[name])
        sparse_proposal_seconds += time.perf_counter() - started
        checked = []
        for candidate in candidates:
            offset = candidate["offset"]
            key = (offset, offset + length)
            if key not in replay_cache:
                restored, seconds = read_grids(source, window=key)
                exact = (exact_range(restored, *key)
                         and all(dense_hash.get(t) == grid_identity(sample)
                                 for t, sample in restored))
                started = time.perf_counter()
                frames = describe(restored)
                replay_cache[key] = dict(frames=frames, exact=exact,
                                         seconds=seconds + time.perf_counter() - started,
                                         samples=len(restored), visual=False)
            entry = replay_cache[key]
            entry["visual"] |= candidate["visual"]
            matched = entry["exact"] and verify(entry["frames"], features, candidate)
            checked.append(dict(**candidate, exact_window=entry["exact"],
                                descriptor_verified=matched))
        correct = [row for row in checked if row["offset"] == expected
                   and row["descriptor_verified"]]
        rows.append(dict(query=name, planted_offset_ticks=expected,
                         audio_present=name in names, audio_offsets=offsets[name],
                         dense_localized=any(c["offset"] == expected for c in baseline),
                         dense_wrong_verified=sum(c["offset"] != expected for c in baseline),
                         keyframe_localized=any(c["visual"] for c in correct),
                         hybrid_localized=bool(correct),
                         wrong_verified=sum(c["offset"] != expected and c["descriptor_verified"]
                                            for c in checked),
                         candidates=checked))
    replay_seconds = sum(x["seconds"] for x in replay_cache.values())
    visual_replay_seconds = sum(x["seconds"] for x in replay_cache.values() if x["visual"])
    positives = [r for r in rows if r["planted_offset_ticks"] is not None]
    negatives = [r for r in rows if r["planted_offset_ticks"] is None]
    by_name = {r["query"]: r for r in rows}
    # Require the known shared soundtrack to produce a proposal for the
    # visual-only negative too, so the negative is actually exercised.
    valid = (all(r["dense_localized"] for r in positives[:3])
             and not any(r["dense_wrong_verified"] or r["wrong_verified"] for r in negatives)
             and all(x["exact"] for x in replay_cache.values())
             and all(not r["keyframe_localized"] or r["hybrid_localized"] for r in positives)
             and 144 in by_name["between"]["audio_offsets"]
             and 144 in by_name["unrelated"]["audio_offsets"]
             and by_name["between"]["hybrid_localized"]
             and not by_name["cropped"]["audio_offsets"])
    return dict(valid=valid, gop=192, source_samples=len(dense),
                keyframe_samples=len(sparse), acoustic_seconds=acoustic_seconds,
                dense_reference_seconds=dense_seconds + dense_feature_seconds
                + query_seconds + dense_proposal_seconds,
                keyframe_source_seconds=keyframe_seconds + keyframe_feature_seconds,
                query_seconds=query_seconds, sparse_proposal_seconds=sparse_proposal_seconds,
                replay_seconds=replay_seconds, visual_replay_seconds=visual_replay_seconds,
                replay_windows=len(replay_cache), replay_samples=sum(x["samples"] for x in replay_cache.values()),
                dense_localized=sum(r["dense_localized"] for r in positives),
                keyframe_localized=sum(r["keyframe_localized"] for r in positives),
                hybrid_localized=sum(r["hybrid_localized"] for r in positives),
                wrong_verified=sum(r["wrong_verified"] for r in rows),
                rows=rows)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    if args.output.exists():
        parser.error("refusing to overwrite report")
    exe = args.uncopy.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="uncopy-hybrid-") as work:
        result = experiment(exe, Path(work))
    result.update(schema_version=1, generated_only=True, research_only=True,
                  ffmpeg=tool_version("ffmpeg"), ffprobe=tool_version("ffprobe"),
                  note="Audio offsets are proposals. Generated WAV origins are known; "
                       "real muxed audio/video origins need explicit mapping. "
                       "Missing candidates remain unknown. Descriptor verification is not product evidence. "
                       "Timings exclude generation and share selective replay; not end-to-end speedup.")
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(result, file, indent=2, allow_nan=False)
        file.write("\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(not result["valid"])


if __name__ == "__main__":
    raise SystemExit(main())
