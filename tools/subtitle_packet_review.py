"""Read-only, bounded demuxed SubRip packet comparison; no source paths inferred from reports."""
import argparse
import hashlib
import json
import os
import re
import stat
import subprocess
import sys
import tempfile
import threading
from fractions import Fraction
from pathlib import Path


MAX_SOURCE = 128 * 1024 * 1024
MAX_STREAMS = 8
MAX_PACKETS = 4096
MAX_PAYLOAD = 256 * 1024
MAX_OUTPUT = 2 * 1024 * 1024
TIMEOUT = 15


class Inconclusive(Exception):
    pass


def probe(path, args, limit):
    """Bound captured output even for very many packets or one enormous packet."""
    command = ["ffprobe", "-v", "warning", "-protocol_whitelist", "file",
               "-f", "matroska", *args, "-of", "json", "-i", str(path)]
    with subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT) as proc:
        captured = []
        def read():
            captured.append(proc.stdout.read(limit + 1))
            if len(captured[0]) > limit:
                proc.kill()
        worker = threading.Thread(target=read)
        worker.start()
        try:
            proc.wait(timeout=TIMEOUT)
        except subprocess.TimeoutExpired as e:
            proc.kill()
            raise Inconclusive("probe timeout") from e
        finally:
            worker.join()
        if len(captured[0]) > limit:
            raise Inconclusive("probe output cap")
        if proc.returncode:
            raise Inconclusive("Matroska probe failed")
        try:
            obj = json.loads(captured[0])
            if not isinstance(obj, dict):
                raise ValueError()
            return obj
        except (ValueError, UnicodeError) as e:
            # Even a demuxer warning preceding otherwise valid JSON fails closed.
            raise Inconclusive("probe warned or returned incomplete JSON") from e


def source_hash(path, cap, target=None):
    """Hash a bounded local regular file and optionally create an exclusive snapshot."""
    path = Path(path)
    info = path.stat()
    if not stat.S_ISREG(info.st_mode):
        raise Inconclusive("not a regular file")
    if info.st_size > cap:
        raise Inconclusive("source size cap")
    digest = hashlib.sha256()
    size = 0
    # O_NONBLOCK avoids hanging on a FIFO swapped in after stat on POSIX.
    fd = os.open(path, os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0))
    with os.fdopen(fd, "rb") as f:
        if not stat.S_ISREG(os.fstat(f.fileno()).st_mode):
            raise Inconclusive("not a regular file")
        while chunk := f.read(min(1024 * 1024, cap - size + 1)):
            size += len(chunk)
            if size > cap:
                raise Inconclusive("source size cap")
            if target:
                target.write(chunk)
            digest.update(chunk)
    return {"size_bytes": size, "sha256": digest.hexdigest()}


def unpack(row, remaining):
    """Require the hexdump bytes to match both reported size and independent packet hash."""
    size = int(row["size"])
    if size <= 0 or size > remaining:
        raise Inconclusive("empty packet or payload cap")
    data = bytearray()
    for line in row["data"].strip("\n").split("\n"):
        m = re.fullmatch(r"([0-9A-Fa-f]{8}): (.{39})  .*", line)
        if not m or int(m[1], 16) != len(data):
            raise Inconclusive("unsupported packet dump")
        raw = bytes.fromhex(m[2])
        if len(raw) != min(16, size - len(data)):
            raise Inconclusive("incomplete packet dump")
        data.extend(raw)
    if len(data) != size or row["data_hash"] != "SHA256:" + hashlib.sha256(data).hexdigest():
        raise Inconclusive("packet size or digest mismatch")
    return bytes(data)


def inspect_track(path, stream, packet_cap):
    if stream.get("codec_name") != "subrip" or stream.get("extradata_size", 0) != 0:
        raise Inconclusive("unsupported codec or codec-private data")
    index = stream["index"]
    base = Fraction(stream["time_base"])
    if base <= 0:
        raise Inconclusive("invalid time base")
    obj = probe(path, ["-select_streams", str(index), "-show_packets", "-show_data",
                       "-show_data_hash", "sha256", "-show_entries",
                       "packet=stream_index,pts,duration,size,flags,data,data_hash:"
                       "packet_side_data=side_data_type"], MAX_OUTPUT)
    packets = obj["packets"]
    if not isinstance(packets, list) or not 0 < len(packets) <= packet_cap:
        raise Inconclusive("empty packet sequence or packet cap")
    payloads, times = [], []
    budget = MAX_PAYLOAD
    for p in packets:
        if (p["stream_index"] != index or p.get("side_data_list") or
                "C" in p["flags"] or "D" in p["flags"]):
            raise Inconclusive("unexpected stream, packet flags or side data")
        if type(p["pts"]) is not int or type(p["duration"]) is not int or p["duration"] <= 0:
            raise Inconclusive("missing or nonpositive cue extent")
        raw = unpack(p, budget)
        budget -= len(raw)
        payloads.append(raw)
        times.append((p["pts"] * base, p["duration"] * base))
    return payloads, times


def inspect(path, packet_cap):
    obj = probe(path, ["-select_streams", "s", "-show_entries",
                       "stream=index,codec_type,codec_name,time_base,extradata_size"], 64 * 1024)
    streams = obj["streams"]
    if not isinstance(streams, list) or len(streams) > MAX_STREAMS:
        raise Inconclusive("inventory or track count cap")
    rows, evidence = [], {}
    for stream in streams:
        i = stream["index"]
        if (type(i) is not int or i < 0 or stream.get("codec_type") != "subtitle" or
                i in evidence):
            raise Inconclusive("invalid stream identity")
        row = {"index": i, "codec": stream.get("codec_name")}
        evidence[i] = None
        try:
            evidence[i] = inspect_track(path, stream, packet_cap)
            row.update(status="observed", packet_count=len(evidence[i][0]),
                       payload_bytes=sum(map(len, evidence[i][0])))
        except (Inconclusive, ValueError, KeyError, TypeError, ZeroDivisionError) as e:
            row.update(status="inconclusive", reason=str(e) if isinstance(e, Inconclusive)
                       else "missing or invalid packet evidence")
        rows.append(row)
    return rows, evidence


def compare(left, right, cap=MAX_SOURCE, packet_cap=MAX_PACKETS):
    if not (0 < cap <= MAX_SOURCE and 0 < packet_cap <= MAX_PACKETS):
        raise ValueError("invalid budget")
    paths = {"left": Path(left), "right": Path(right)}
    out = {"format": "uncopy.subtitle-packet-review", "schema_version": 1,
           "profile": "matroska-subrip-demuxed-payload-pts-duration-v1",
           "limits": {"source_bytes_each": cap, "subtitle_tracks_each": MAX_STREAMS,
                      "packets_per_track": packet_cap, "payload_bytes_per_track": MAX_PAYLOAD,
                      "packet_probe_output_bytes": MAX_OUTPUT, "timeout_per_probe_seconds": TIMEOUT},
           "files": {}, "comparisons": []}
    sides = {}
    with tempfile.TemporaryDirectory(prefix="uncopy-subtitles-") as directory:
        for side, source in paths.items():
            entry = out["files"][side] = {"status": "inconclusive", "path": str(source)}
            try:
                snapshot = Path(directory) / (side + ".mkv")
                with snapshot.open("xb") as target:
                    entry["identity"] = source_hash(source, cap, target)
                rows, evidence = inspect(snapshot, packet_cap)
                entry.update(status="inventory_observed", tracks=rows)
                sides[side] = evidence
            except (Inconclusive, OSError, TypeError, ValueError, KeyError) as e:
                entry["reason"] = str(e) if isinstance(e, Inconclusive) else "source or inventory unavailable"
        # A scan is of the immutable private copy, not two potentially different file versions.
        # Recheck both named sources before offering any cross-file evidence.
        for side, source in paths.items():
            entry = out["files"][side]
            if side not in sides:
                continue
            try:
                if source_hash(source, cap) != entry["identity"]:
                    raise Inconclusive("source changed")
            except (Inconclusive, OSError):
                sides.pop(side)
                entry.pop("tracks", None)
                entry.update(status="inconclusive", reason="source changed or unavailable on recheck")
    if len(sides) == 2:
        for i, a in sides["left"].items():
            for j, b in sides["right"].items():
                result = {"left_index": i, "right_index": j, "status": "inconclusive"}
                if a is not None and b is not None:
                    result.update(status="compared",
                                  ordered_packet_payloads_equal=a[0] == b[0],
                                  ordered_presentation_times_and_durations_equal=a[1] == b[1])
                out["comparisons"].append(result)
    out["limitations"] = [
        "Compares only observed demuxed SubRip packets, in demux order, within bounded Matroska files.",
        "Timing uses exact container PTS and duration, not offset-normalized or rendered playback timing.",
        "Different bytes or times do not prove unique text; matching bytes and times do not compare "
        "language, flags, metadata, other tracks, styling, or rendering.",
        "A missing, incomplete, unprobed or unsupported counterpart is not a deletion verdict."]
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("left", type=Path)
    parser.add_argument("right", type=Path)
    parser.add_argument("--max-source-bytes", type=int, default=MAX_SOURCE)
    parser.add_argument("--max-packets", type=int, default=MAX_PACKETS)
    args = parser.parse_args()
    try:
        print(json.dumps(compare(args.left, args.right, args.max_source_bytes, args.max_packets),
                         indent=2, allow_nan=False))
    except ValueError as e:
        parser.error(str(e))


if __name__ == "__main__":
    main()
