"""Generated-only audio, packet and sparse visual discovery.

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
from decoder_fixtures import encode
from decoder_research import anchors, packets, propose as packet_proposal, timed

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


def packet_offset(source, query, length, count):
    """Only unambiguous in-range offsets on this generated 8 Hz timeline."""
    peak = packet_proposal(source, query)
    if peak is None:
        return None
    scaled = peak["source_minus_query"] * HZ
    if not math.isfinite(scaled) or scaled != round(scaled):
        return None
    tick = round(scaled)
    return tick if 0 <= tick <= count - length else None


def candidate_union(visual, offsets, packet=None, replay=()):
    """Preserve each retrieval channel independently of the verification result."""
    result = {}

    def add(offset, rotation, channel):
        row = result.setdefault((offset, rotation), dict(
            offset=offset, rotation=rotation, visual=False, audio=False,
            packet=False, replay=False))
        row[channel] = True

    for row in visual:
        add(row["offset"], row["rotation"], "visual")
    for offset in offsets:
        for rotation in range(4):
            add(offset, rotation, "audio")
    if packet is not None:
        # Identical payloads say nothing about display orientation.
        for rotation in range(4):
            add(packet, rotation, "packet")
    for row in replay:
        add(row["offset"], row["rotation"], "replay")
    return list(result.values())


def coalesce(windows, count):
    """Union half-open tick ranges, without filling unrequested gaps."""
    merged = []
    for start, end in sorted(windows):
        if not (type(start) is int and type(end) is int and 0 <= start < end <= count):
            raise ValueError("invalid candidate interval")
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(end, merged[-1][1]))
        else:
            merged.append((start, end))
    return merged


def replay_windows(source, windows, reference):
    """Check every output against the oracle before exposing any descriptors."""
    frames = []
    for start, end in windows:
        restored, _ = read_grids(source, window=(start, end))
        if not exact_range(restored, start, end) or any(
                reference.get(t) != grid_identity(sample) for t, sample in restored):
            raise ValueError("selective replay differs from exhaustive source")
        frames.extend(describe(restored))
    return frames


def covered_proposals(frames, features, count, windows):
    """Reuse decoded ranges for other queries without seeking across holes."""
    # Restrict before scoring and ranking. Partial windows must neither
    # consume a candidate slot nor imply information about missing frames.
    offsets = {tick for a, b in windows for tick in range(a, b - len(features) + 1)}
    return propose(frames, features, count, allowed_offsets=offsets) if offsets else []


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
        if name in {"cropped", "copied"}:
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
    # Cut between source keyframes. MP4 may carry decoder preroll and
    # trailing B frames, so bound the displayed query to its first five seconds.
    copy = encode(video / "copied.mp4", "-ss", 26, "-i", source, "-t", 5,
                  "-map", "0:v:0", "-c:v", "copy")
    queries.append(("copied", copy, 26 * HZ, 5 * HZ))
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

    started = time.perf_counter()
    source_packets = anchors(packets(source)[0])
    packet_seconds = time.perf_counter() - started
    query_seconds = dense_proposal_seconds = sparse_proposal_seconds = 0.0
    requests = set()
    original_requests = set()
    prepared = []
    for name, path, expected, length in queries:
        grids, elapsed = read_grids(path, window=(0, length) if name == "copied" else None)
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
        packet = packet_offset(source_packets, anchors(packets(path)[0]), length, count)
        packet_seconds += time.perf_counter() - started
        started = time.perf_counter()
        visual = propose(sparse_features, features, count)
        for c in candidate_union(visual, offsets[name], packet):
            interval = (c["offset"], c["offset"] + length)
            requests.add(interval)
            if c["visual"] or c["audio"]:
                original_requests.add(interval)
        prepared.append((name, expected, features, baseline, visual, packet))
        sparse_proposal_seconds += time.perf_counter() - started

    windows = coalesce(requests, count)
    started = time.perf_counter()
    replayed = replay_windows(source, windows, dense_hash)
    replay_seconds = time.perf_counter() - started
    rows = []
    started = time.perf_counter()
    for name, expected, features, baseline, visual, packet in prepared:
        extra = covered_proposals(replayed, features, count, windows)
        checked = []
        for candidate in candidate_union(visual, offsets[name], packet, extra):
            matched = verify(replayed, features, candidate)
            checked.append(dict(**candidate, exact_window=True, descriptor_verified=matched))
        orientation = 3 if name == "rotated" else 0

        def localized(row):
            return row["offset"] == expected and row["rotation"] == orientation

        correct = [row for row in checked if localized(row) and row["descriptor_verified"]]
        rows.append(dict(query=name, planted_offset_ticks=expected,
                         planted_rotation=orientation if expected is not None else None,
                         audio_present=name in names, audio_offsets=offsets[name],
                         packet_offset=packet,
                         dense_localized=any(map(localized, baseline)),
                         dense_wrong_verified=sum(not localized(c) for c in baseline),
                         keyframe_localized=any(c["visual"] for c in correct),
                         audio_visual_localized=any(c["visual"] or c["audio"] for c in correct),
                         packet_localized=any(c["packet"] for c in correct),
                         hybrid_localized=bool(correct),
                         wrong_proposals=sum(not localized(c) for c in checked),
                         wrong_verified=sum(not localized(c) and c["descriptor_verified"]
                                            for c in checked),
                         candidates=checked))
    verification_seconds = time.perf_counter() - started
    positives = [r for r in rows if r["planted_offset_ticks"] is not None]
    by_name = {r["query"]: r for r in rows}
    # Require the known shared soundtrack to produce a proposal for the
    # visual-only negative too, so the negative is actually exercised.
    valid = (all(r["dense_localized"] for r in positives)
             and not any(r["dense_wrong_verified"] for r in rows)
             and len(replayed) < sum(end - start for start, end in requests)
             and not any(r["wrong_verified"] for r in rows)
             and all(r["hybrid_localized"] for r in positives)
             and 144 in by_name["between"]["audio_offsets"]
             and 144 in by_name["unrelated"]["audio_offsets"]
             and by_name["between"]["audio_visual_localized"]
             and not by_name["cropped"]["audio_offsets"]
             and any(c["replay"] and c["descriptor_verified"]
                     for c in by_name["cropped"]["candidates"])
             and not by_name["copied"]["audio_offsets"]
             and by_name["copied"]["packet_localized"])
    return dict(valid=valid, gop=192, source_samples=len(dense),
                keyframe_samples=len(sparse), acoustic_seconds=acoustic_seconds,
                dense_reference_seconds=dense_seconds + dense_feature_seconds
                + query_seconds + dense_proposal_seconds,
                keyframe_source_seconds=keyframe_seconds + keyframe_feature_seconds,
                query_seconds=query_seconds, sparse_proposal_seconds=sparse_proposal_seconds,
                packet_seconds=packet_seconds, replay_seconds=replay_seconds,
                verification_seconds=verification_seconds,
                audio_visual_windows=len(original_requests),
                audio_visual_samples=sum(b - a for a, b in original_requests),
                unmerged_windows=len(requests), unmerged_samples=sum(b - a for a, b in requests),
                replay_intervals=windows, replay_windows=len(windows), replay_samples=len(replayed),
                unobserved_dense_ticks=count - len(replayed),
                audio_visual_localized=sum(r["audio_visual_localized"] for r in positives),
                packet_localized=sum(r["packet_localized"] for r in positives),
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
    result.update(schema_version=2, generated_only=True, research_only=True,
                  ffmpeg=tool_version("ffmpeg"), ffprobe=tool_version("ffprobe"),
                  note="Audio and packet offsets are proposals. Generated WAV origins are known; "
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
