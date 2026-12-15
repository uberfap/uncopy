"""Read-only, bounded stream identity screening. Never authorizes fingerprint reuse.

Only proposed identical H264 video streams in the same demuxer are counted.
No private paths, packet digests or stream identities are written to the report.
"""
import argparse
from collections import Counter, defaultdict
from fractions import Fraction
import hashlib
import json
import math
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import threading
import time

from decoder_benchmark import tool_version
from decoder_fixtures import encode
from decoder_research import decode, scenes

DEMUXER = "mov,mp4,m4a,3gp,3g2,mj2"
HASH = re.compile(r"SHA256:[0-9a-fA-F]{64}\Z")
PACKET_FIELDS = {"codec_type", "stream_index", "pts", "dts",
                 "duration", "size", "flags", "data_hash"}
MAX_PACKETS = 1_500_000
MAX_HEADER = 128 * 1024
MAX_LINE = 4096
MAX_PACKET_OUTPUT = MAX_PACKETS * 512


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


def bounded_probe(arguments, consume, max_line, max_bytes, timeout):
    """Stream local ffprobe stdout; fail on stderr, timeout or output limits."""
    with subprocess.Popen(["ffprobe", "-v", "error", "-protocol_whitelist", "file",
                           *map(str, arguments)], stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        expired = threading.Event()
        diagnostic = threading.Event()

        def kill():
            try:
                child.kill()
            except OSError:
                pass

        def expire():
            expired.set()
            kill()

        def drain_error():
            if child.stderr.read(1):
                diagnostic.set()
                kill()

        watchdog = threading.Timer(timeout, expire)
        reader = threading.Thread(target=drain_error, daemon=True)
        watchdog.start()
        reader.start()
        try:
            total = 0
            while True:
                line = child.stdout.readline(max_line + 1)
                if not line:
                    break
                total += len(line)
                if len(line) > max_line or total > max_bytes or not line.endswith(b"\n"):
                    raise ValueError("probe output exceeded bound or was truncated")
                consume(line)
            status = child.wait()
            reader.join()
            if expired.is_set() or diagnostic.is_set() or status:
                raise ValueError("probe failed, emitted diagnostics or timed out")
        finally:
            watchdog.cancel()
            kill()
            child.wait()
            reader.join()
            watchdog.join()


class UnsupportedHeader(ValueError):
    """Fixed diagnostic category, not private ffprobe output."""


def header(path, timeout=180):
    data = bytearray()
    bounded_probe(["-select_streams", "V:0", "-show_streams", "-show_format",
                   "-show_data_hash", "sha256", "-of", "json", path],
                  data.extend, MAX_HEADER, MAX_HEADER, timeout)
    doc = json.loads(data)
    value, reason = metadata(doc)
    if value is None:
        raise UnsupportedHeader(reason)
    key = header_key(doc)
    stream = doc["streams"][0]
    count = str(stream.get("nb_frames", ""))
    index = stream.get("index")
    if (not count.isascii() or not count.isdecimal()
            or not 1 <= int(count) <= MAX_PACKETS or type(index) is not int or index < 0):
        return None
    duration = float(stream["duration"])
    if not math.isfinite(duration) or duration <= 0 or duration > 21600:
        return None
    return key, index, int(count), duration


class PacketDigest:
    """Canonical integer packet timing plus SHA256 of each compressed payload."""
    def __init__(self, header_info):
        key, self.index, self.expected, _ = header_info
        self.digest = hashlib.sha256(b"uncopy-stream-screen-v1\0" + bytes.fromhex(key))
        self.count = 0
        self.previous_dts = None

    def add(self, line):
        fields = line.rstrip(b"\r\n").decode("ascii").split("|")
        if fields.pop(0) != "packet":
            raise ValueError("unexpected packet section")
        row = {}
        for field in fields:
            key, sep, value = field.partition("=")
            if not sep or key not in PACKET_FIELDS or key in row:
                raise ValueError("unexpected packet metadata or side data")
            row[key] = value
        if set(row) != PACKET_FIELDS:
            raise ValueError("incomplete packet metadata")
        if row["codec_type"] != "video" or row["stream_index"] != str(self.index):
            raise ValueError("unexpected stream identity")
        if not is_hash(row["data_hash"]) or not re.fullmatch(r"[K_]+", row["flags"]):
            raise ValueError("unknown packet flags or hash")
        if len(row["flags"]) > 8:
            raise ValueError("oversized packet flags")
        def integer(key):
            value = row[key]
            if not re.fullmatch(r"-?[0-9]+", value):
                raise ValueError("noninteger packet metadata")
            number = int(value)
            if not -(2**63) <= number < 2**63:
                raise ValueError("packet integer outside bound")
            return number
        pts, dts, duration, size = map(integer, ("pts", "dts", "duration", "size"))
        if (duration <= 0 or size <= 0 or self.count >= self.expected
                or self.previous_dts is not None and dts <= self.previous_dts
                or self.count == 0 and not row["flags"].startswith("K")):
            raise ValueError("unsupported packet timeline or count")
        self.digest.update(struct.pack(">qqqQ", pts, dts, duration, size))
        self.digest.update(bytes([len(row["flags"])]))
        self.digest.update(row["flags"].encode("ascii"))
        self.digest.update(bytes.fromhex(row["data_hash"][7:]))
        self.previous_dts = dts
        self.count += 1

    def finish(self):
        if self.count != self.expected:
            raise ValueError("packet count disagrees with header")
        return self.digest.hexdigest()


def packet_signature(path, info, timeout=180):
    digest = PacketDigest(info)
    bounded_probe(["-select_streams", "V:0", "-show_packets", "-show_data_hash", "sha256",
                   "-show_entries", "packet=codec_type,stream_index,pts,dts,duration,size,flags,data_hash:packet_side_data=side_data_type",
                   "-of", "compact=p=1:nk=0", path],
                  digest.add, MAX_LINE, MAX_PACKET_OUTPUT, timeout)
    return digest.finish()


def stamp(path):
    stat = path.stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns


def screen(files, timeout=180):
    groups = defaultdict(list)
    rejected = Counter()
    identities = {}
    start = time.perf_counter()
    for path in files:
        try:
            before = stamp(path)
            info = header(path, timeout)
            if stamp(path) != before:
                rejected["changed"] += 1
            elif info is None:
                rejected["header_unsupported"] += 1
            else:
                groups[info[0]].append((path, info, before))
        except UnsupportedHeader as error:
            rejected[str(error)] += 1
        except (OSError, ValueError, TypeError, KeyError, OverflowError):
            rejected["header_failed"] += 1
    header_seconds = time.perf_counter() - start
    shortlisted = sum(len(group) for group in groups.values() if len(group) > 1)
    start = time.perf_counter()
    for group in groups.values():
        if len(group) < 2:
            continue
        for path, info, before in group:
            try:
                if stamp(path) != before:
                    rejected["changed"] += 1
                    continue
                signature = packet_signature(path, info, timeout)
                if stamp(path) != before:
                    rejected["changed"] += 1
                    continue
                identities[path] = (signature, info[3])
            except (OSError, ValueError, TypeError, KeyError, OverflowError):
                rejected["packet_failed"] += 1
    # Recheck after the complete screen, not only after each individual probe.
    for path, _, before in (entry for group in groups.values() for entry in group):
        if path in identities:
            try:
                if stamp(path) == before:
                    continue
            except OSError:
                pass
            del identities[path]
            rejected["changed"] += 1
    by_signature = defaultdict(list)
    for path, (signature, duration) in identities.items():
        by_signature[signature].append((path, duration))
    duplicates = [group for group in by_signature.values() if len(group) > 1]
    result = dict(files_examined=len(files), header_admitted=sum(map(len, groups.values())),
                  shortlisted_files=shortlisted, packet_admitted=len(identities),
                  rejected=dict(rejected), header_seconds=header_seconds,
                  packet_seconds=time.perf_counter() - start,
                  proposed_groups=len(duplicates),
                  group_sizes=sorted(len(group) for group in duplicates),
                  proposed_duplicate_files=sum(len(group) - 1 for group in duplicates),
                  proposed_duplicate_duration_seconds=sum(sum(d for _, d in group[1:])
                                                          for group in duplicates))
    return result, duplicates


def generated_files(root, seconds, size="640:360"):
    source = scenes(root / "source.mp4", 314, seconds, 48, size, square_pixels=True)
    audio = encode(root / "audio.mp4", "-i", source, "-f", "lavfi", "-i",
                   f"sine=frequency=375:duration={seconds}", "-map", "0:v:0",
                   "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac")
    rotated = encode(root / "rotated.mp4", "-display_rotation", 90, "-i", source,
                     "-map", "0:v:0", "-c", "copy")
    shifted = encode(root / "shifted.mp4", "-itsoffset", 1, "-i", source,
                     "-map", "0:v:0", "-c", "copy")
    remux = encode(root / "remux.mkv", "-i", source, "-map", "0:v:0", "-c", "copy")
    other = scenes(root / "other.mp4", 715, seconds, 48, size, square_pixels=True)
    return [source, audio, rotated, shifted, remux, other]


def generated_control(root, seconds):
    files = generated_files(root, seconds)
    source, audio, rotated = files[:3]
    result, groups = screen(files)
    # Check every source, including rejected candidates, against exhaustive
    # decoding. The screen does not use this evidence to propose identities.
    grids = {p: decode(p)[0] for p in files}
    pairs = [set(p for p, _ in group) for group in groups]
    result["generated_seconds"] = seconds
    result["all_proposals_grid_equal"] = all(
        grids[group[0][0]] == grids[p] for group in groups for p, _ in group[1:])
    result["valid"] = (pairs == [{source, audio}] and grids[source] == grids[audio]
                       and grids[source] != grids[rotated]
                       and result["all_proposals_grid_equal"])
    return result


def library_files(root, maximum):
    files = []
    for directory, dirs, names in os.walk(root, followlinks=False):
        dirs[:] = sorted(d for d in dirs if not (Path(directory) / d).is_symlink())
        for name in sorted(names):
            path = Path(directory) / name
            if path.suffix.lower() not in (".mp4", ".mov", ".m4v") or path.is_symlink() or not path.is_file():
                continue
            if len(files) >= maximum:
                return files, True
            files.append(path)
    return files, False


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--generated", action="store_true")
    source.add_argument("--library", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--max-files", type=int, default=500, choices=range(2, 10001))
    parser.add_argument("--timeout", type=int, default=180, choices=range(10, 601))
    parser.add_argument("--generated-seconds", type=int, default=12, choices=(12, 180))
    args = parser.parse_args(argv)
    if args.output.exists():
        parser.error("refusing to overwrite report")
    if args.generated:
        with tempfile.TemporaryDirectory(prefix="uncopy-stream-screen-") as work:
            result = generated_control(Path(work), args.generated_seconds)
    else:
        if not args.library.is_dir():
            parser.error("library must be a directory")
        files, truncated = library_files(args.library, args.max_files)
        result, _ = screen(files, args.timeout)
        result["file_limit_reached"] = truncated
    result.update(schema_version=1, research_only=True, generated=args.generated,
                  ffmpeg=tool_version("ffmpeg"), ffprobe=tool_version("ffprobe"),
                  note="Proposals only. Not cache reuse, visual proof, audio equivalence or retention advice. Metadata stability is not a source hash.")
    with args.output.open("x", encoding="utf-8") as file:
        json.dump(result, file, indent=2, allow_nan=False)
        file.write("\n")
    print(json.dumps(result, indent=2, allow_nan=False))
    return int(args.generated and not result["valid"])


if __name__ == "__main__":
    raise SystemExit(main())
