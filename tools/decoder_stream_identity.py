"""Generated-only whole-stream identity lab. Never authorizes cache reuse.

A packet-only hash is intentionally compared with a narrow, conservative
same-demuxer signature and exhaustive decoded grids. Unknown metadata
or packet side data is rejected. This is not a proof of decoder equality.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import tempfile
from fractions import Fraction

from decoder_benchmark import tool_version
from decoder_fixtures import encode
from decoder_research import decode, scenes, timed

MAX_PACKETS = 4096
MAX_PROBE_BYTES = 16 * 1024 * 1024
DEMUXER = "mov,mp4,m4a,3gp,3g2,mj2"
HASH = re.compile(r"SHA256:[0-9a-fA-F]{64}\Z")
PACKET_FIELDS = {"codec_type", "stream_index", "pts", "pts_time", "dts",
                 "dts_time", "duration", "duration_time", "size", "pos",
                 "flags", "data_hash"}


def canonical(value):
    raw = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(raw.encode()).hexdigest()


def is_hash(value):
    return isinstance(value, str) and HASH.fullmatch(value) is not None


def positive_rational(value):
    try:
        return Fraction(value) > 0
    except (TypeError, ValueError, ZeroDivisionError, OverflowError):
        return False


def metadata(data):
    """Common exposed metadata; reject uncertain headers, never prove equality."""
    streams, fmt = data.get("streams"), data.get("format")
    if (not isinstance(streams, list) or len(streams) != 1
            or not isinstance(streams[0], dict) or not isinstance(fmt, dict)):
        return None, "missing selected video metadata"
    s = streams[0]
    if (fmt.get("format_name") != DEMUXER or s.get("codec_name") != "h264"
            or s.get("codec_type") != "video" or s.get("is_avc") != "true"):
        return None, "outside narrow AVC/MOV scope"
    if s.get("side_data_list") or s.get("side_data"):
        return None, "unsupported stream side data"
    if (not is_hash(s.get("extradata_hash"))
            or not isinstance(s.get("disposition"), dict)
            or s["disposition"].get("attached_pic") != 0
            or s["disposition"].get("dependent") != 0
            or not positive_rational(s.get("time_base"))
            or not positive_rational(s.get("duration"))
            or not positive_rational(fmt.get("duration"))
            or any(type(s.get(k)) is not int or s[k] <= 0 for k in ("width", "height"))
            or type(s.get("start_pts")) is not int
            or type(s.get("duration_ts")) is not int
            or not all(isinstance(s.get(k), str) and s[k]
                       for k in ("pix_fmt", "start_time", "sample_aspect_ratio"))
            or not isinstance(fmt.get("start_time"), str)):
        return None, "required decoder or timeline metadata absent"
    stream = {k: v for k, v in s.items() if k != "index"}
    container = {k: v for k, v in fmt.items() if k not in (
        "filename", "size", "bit_rate", "nb_streams", "nb_programs",
        "nb_stream_groups", "probe_score")}
    return (stream, container), None


def header_key(data):
    """Cheap shortlist key, not a fingerprint or proof of stream equality."""
    value, _ = metadata(data)
    if value is None:
        return None
    stream, container = value
    # ffprobe only reports nb_read_packets after packet enumeration.
    # Omit it here, but retain it in the strict packet signature.
    stream = {k: v for k, v in stream.items() if k != "nb_read_packets"}
    return canonical([stream, container])


def signatures(data):
    """Return a packet-only proposal and a narrow strict proposal or rejection."""
    rows = data.get("packets")
    if (not isinstance(rows, list) or not 1 <= len(rows) <= MAX_PACKETS
            or not all(isinstance(p, dict) and is_hash(p.get("data_hash")) for p in rows)):
        return None, None, "invalid or oversized packet sequence"
    payload = canonical([p["data_hash"].lower() for p in rows])
    value, reason = metadata(data)
    if value is None:
        return payload, None, reason
    if any(set(p) - PACKET_FIELDS for p in rows):
        return payload, None, "unsupported packet side data"
    s = data["streams"][0]
    previous_dts = None
    packets = []
    for p in rows:
        flags = p.get("flags")
        if (p.get("stream_index") != s.get("index")
                or p.get("codec_type") != "video"
                or any(type(p.get(k)) is not int for k in ("pts", "dts", "duration"))
                or p["duration"] <= 0 or not positive_rational(p.get("size"))
                or not isinstance(flags, str) or not re.fullmatch(r"[K_]+", flags)
                or (previous_dts is not None and p["dts"] <= previous_dts)):
            return payload, None, "unsupported packet timeline or flags"
        previous_dts = p["dts"]
        packets.append({k: p[k] for k in ("pts", "dts", "duration", "size", "flags", "data_hash")})
    if not packets[0]["flags"].startswith("K"):
        return payload, None, "first packet not marked keyframe"
    stream, container = value
    return payload, canonical([stream, container, packets]), None


def header_probe(path):
    result, elapsed = timed(["ffprobe", "-v", "error", "-protocol_whitelist", "file",
                             "-select_streams", "V:0", "-show_streams", "-show_format",
                             "-show_data_hash", "sha256", "-of", "json", path])
    if result.stderr or len(result.stdout) > MAX_PROBE_BYTES:
        raise ValueError("generated header probe failed or exceeded expected size")
    return header_key(json.loads(result.stdout)), elapsed


def probe(path):
    result, elapsed = timed(["ffprobe", "-v", "error", "-protocol_whitelist", "file",
                             "-select_streams", "V:0", "-show_streams", "-show_packets",
                             "-show_format", "-show_data_hash", "sha256", "-of", "json", path])
    if result.stderr or len(result.stdout) > MAX_PROBE_BYTES:
        raise ValueError("generated probe failed or exceeded expected size")
    return signatures(json.loads(result.stdout)), elapsed


def fixtures(root, size):
    source = scenes(root / "source.mp4", 314, 12, 48, size, square_pixels=True)
    audio = encode(root / "audio.mp4", "-i", source, "-f", "lavfi", "-i",
                   "sine=frequency=375:duration=12", "-map", "0:v:0", "-map", "1:a:0",
                   "-c:v", "copy", "-c:a", "aac")
    remux = encode(root / "remux.mkv", "-i", source, "-map", "0:v:0", "-c", "copy")
    rotated = encode(root / "rotated.mp4", "-display_rotation", 90, "-i", source,
                     "-map", "0:v:0", "-c", "copy")
    shifted = encode(root / "shifted.mp4", "-itsoffset", 1, "-i", source,
                     "-map", "0:v:0", "-c", "copy")
    truncated = encode(root / "truncated.mp4", "-i", source, "-map", "0:v:0",
                       "-t", 6, "-c", "copy")
    reencoded = encode(root / "reencoded.mp4", "-i", source, "-map", "0:v:0",
                       "-c:v", "libx264", "-threads", 2, "-crf", 27)
    return [source, audio, remux, rotated, shifted, truncated, reencoded]


def experiment(root, size):
    files = fixtures(root, size)
    results = {}
    base_payload = base_strict = base_grids = None
    headers = {p: header_probe(p) for p in files}
    counts = {}
    for key, _ in headers.values():
        if key is not None:
            counts[key] = counts.get(key, 0) + 1
    for path in files:
        header, header_seconds = headers[path]
        (payload, strict, reason), probe_seconds = probe(path)
        grids, decode_seconds = decode(path)
        if path == files[0]:
            base_payload, base_strict, base_grids = payload, strict, grids
            if base_strict is None:
                raise ValueError("source outside strict fixture scope: " + str(reason))
        results[path.stem] = {
            "header_equal": header is not None and header == headers[files[0]][0],
            "header_seconds": header_seconds,
            "shortlisted": header is not None and counts[header] > 1,
            "packet_equal": payload is not None and payload == base_payload,
            "strict_equal": strict is not None and strict == base_strict,
            "strict_rejection": reason,
            "grids_equal": grids == base_grids,
            "samples": len(grids),
            "probe_seconds": probe_seconds,
            "decode_seconds": decode_seconds,
        }
    positive = results["audio"]
    negative = [results[name] for name in ("remux", "rotated", "shifted", "truncated", "reencoded")]
    # All inputs are still fully decoded: any false-positive strict proposal
    # is a failed experiment, never a skipped decode or a reused fingerprint.
    valid = (positive["header_equal"] and positive["shortlisted"]
             and positive["strict_equal"] and positive["grids_equal"]
             and results["rotated"]["packet_equal"] and not results["rotated"]["grids_equal"]
             and results["shifted"]["packet_equal"]
             and all(not row["strict_equal"] for row in negative))
    baseline = results["source"]["decode_seconds"] + positive["decode_seconds"]
    # Cost model includes probing both files and one full reference decode.
    hypothetical = (results["source"]["probe_seconds"] + positive["probe_seconds"]
                    + results["source"]["decode_seconds"])
    # All actual decodes were executed. Model a candidate sieve over the
    # entire fixture, saving only the known validated audio-positive decode.
    all_decode = sum(r["decode_seconds"] for r in results.values())
    all_headers = sum(r["header_seconds"] for r in results.values())
    shortlisted_probes = sum(r["probe_seconds"] for r in results.values() if r["shortlisted"])
    model = all_headers + shortlisted_probes + all_decode - positive["decode_seconds"]
    return dict(size=size, valid=valid, controls=results,
                shortlisted_files=sum(r["shortlisted"] for r in results.values()),
                all_files_decode_seconds=all_decode,
                hypothetical_screened_cost_seconds=model,
                hypothetical_screened_ratio=all_decode / model if model else None,
                two_file_full_decode_seconds=baseline,
                hypothetical_probe_plus_one_decode_seconds=hypothetical,
                hypothetical_ratio=baseline / hypothetical if hypothetical else None)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repeat", type=int, default=1, choices=range(1, 6))
    args = parser.parse_args(argv)
    if args.output.exists():
        parser.error("refusing to overwrite output")
    runs = []
    for trial in range(1, args.repeat + 1):
        for size in ("640:360", "1280:720"):
            with tempfile.TemporaryDirectory(prefix="uncopy-stream-id-") as work:
                row = experiment(Path(work), size)
            runs.append(dict(trial=trial, **row))
    result = dict(schema_version=1, generated_only=True, research_only=True,
                  ffmpeg=tool_version("ffmpeg"), ffprobe=tool_version("ffprobe"),
                  all_valid=all(row["valid"] for row in runs), runs=runs)
    with args.output.open("x", encoding="utf-8") as out:
        json.dump(result, out, indent=2, allow_nan=False)
        out.write("\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(not result["all_valid"])


if __name__ == "__main__":
    raise SystemExit(main())
