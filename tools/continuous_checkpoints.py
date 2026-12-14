"""Generated-only continuous checkpoint transport research; not a product decoder."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import time

GRID = 64 * 64 * 3
HEADER = struct.Struct("<8s32sIII")
SAMPLE = struct.Struct("<Qd")
FRAME = re.compile(rb"\bn:\s*(\d+)\s+pts:\s*(-?\d+)\s+pts_time:\s*(\S+)")
CONFIG = re.compile(rb"config in time_base: 1/(\d+),")
DURATION = 24
WINDOW = 6
RATE = 24
LOG_LIMIT = 4 * 1024 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.digest()


def record_path(root, start):
    return root / f"{start:04}.ucrlab"


def header(key, start, end, hz):
    return HEADER.pack(b"UCRLAB01", key, start, end, hz)


def write_record(root, key, start, end, hz, samples):
    require(len(samples) == (end - start) * hz, "incomplete checkpoint")
    require(all(len(s) == GRID + SAMPLE.size for s in samples), "invalid sample size")
    data = header(key, start, end, hz) + b"".join(samples)
    data += hashlib.sha256(data).digest()
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(dir=root, delete=False) as file:
            temporary = Path(file.name)
            file.write(data)
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, record_path(root, start))
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return len(data)


def read_record(root, key, start, end, hz, timebase):
    count = (end - start) * hz
    size = HEADER.size + count * (GRID + SAMPLE.size) + 32
    with record_path(root, start).open("rb") as file:
        data = file.read(size + 1)
    require(len(data) == size, "invalid checkpoint size")
    require(data[:HEADER.size] == header(key, start, end, hz), "wrong checkpoint identity")
    require(hashlib.sha256(data[:-32]).digest() == data[-32:], "checkpoint checksum mismatch")
    stride = GRID + SAMPLE.size
    samples = [data[i:i + stride] for i in range(HEADER.size, size - 32, stride)]
    for i, sample in enumerate(samples):
        pts, displayed = SAMPLE.unpack_from(sample)
        require(pts == (start * hz + i) * (timebase // hz), "invalid checkpoint PTS")
        require(displayed == (start * hz + i) / hz, "invalid checkpoint timestamp")
    return samples


def command(source, hz, start, end, ordinary=False, paced=False):
    select = rf"select=isnan(prev_selected_t)+gt(floor(t*{hz})\,floor(prev_selected_t*{hz}))"
    prefix = "setpts=PTS-STARTPTS," if ordinary else f"trim=start={start}:end={end},"
    args = ["ffmpeg", "-nostdin", "-hide_banner", "-nostats", "-v", "info", "-xerror",
            "-filter_threads", "1", "-threads", "1"]
    if paced:
        args += ["-readrate", "4"]
    if not ordinary:
        args += ["-copyts", "-ss", str(start)]
    return args + ["-protocol_whitelist", "file", "-i", str(source), "-map", "0:V:0",
                   "-an", "-sn", "-dn", "-vf", prefix + select +
                   ",format=rgb24,scale=64:64:flags=area,showinfo=checksum=0",
                   "-fps_mode", "passthrough", "-threads", "1", "-f", "rawvideo", "pipe:1"]


def session(source, hz, start, end, timebase, consume, ordinary=False, stop_after=None):
    """Poll separate file spools; pair complete RGB grids and validated PTS.

    This prototype retains a temporary session spool, not a bounded pipe queue.
    Only fixed 24-second generated clips are admitted by the caller.
    """
    expected = (end - start) * hz
    require(0 < expected <= DURATION * 8, "session exceeds research bound")
    begin = time.monotonic()
    with tempfile.TemporaryDirectory() as work:
        raw_path, log_path = Path(work) / "raw", Path(work) / "log"
        with raw_path.open("wb") as raw_out, log_path.open("wb") as log_out:
            proc = subprocess.Popen(command(source, hz, start, end, ordinary, stop_after is not None),
                                    stdin=subprocess.DEVNULL, stdout=raw_out, stderr=log_out)
            try:
                with raw_path.open("rb") as raw, log_path.open("rb") as log:
                    times, configured, consumed = [], False, 0
                    last_activity = time.monotonic()
                    previous_sizes = (-1, -1)
                    while True:
                        sizes = raw_path.stat().st_size, log_path.stat().st_size
                        require(sizes[0] <= expected * GRID and sizes[1] <= LOG_LIMIT,
                                "session output bound exceeded")
                        if sizes != previous_sizes:
                            last_activity, previous_sizes = time.monotonic(), sizes
                        while True:
                            position = log.tell()
                            line = log.readline(65537)
                            require(len(line) <= 65536, "oversize diagnostic")
                            if not line.endswith(b"\n"):
                                log.seek(position)
                                break
                            if b"showinfo" not in line:
                                continue
                            config = CONFIG.search(line)
                            if config:
                                require(not configured and int(config[1]) == timebase,
                                        "unexpected filter timebase")
                                configured = True
                            match = FRAME.search(line)
                            if match:
                                index, pts, shown = int(match[1]), int(match[2]), float(match[3])
                                bucket = start * hz + len(times)
                                require(configured and index == len(times) and index < expected and
                                        pts == bucket * (timebase // hz) and shown == bucket / hz,
                                        "missing or displaced frame timestamp")
                                times.append((pts, shown))
                        while consumed < len(times) and (consumed + 1) * GRID <= sizes[0]:
                            grid = raw.read(GRID)
                            require(len(grid) == GRID, "short grid read")
                            consume(SAMPLE.pack(*times[consumed]) + grid)
                            consumed += 1
                            if stop_after is not None and consumed == stop_after:
                                require(proc.poll() is None, "decoder finished before forced interruption")
                                proc.kill()
                                proc.wait(timeout=10)
                                return dict(seconds=time.monotonic() - begin, samples=consumed, interrupted=True)
                        status = proc.poll()
                        if status is not None:
                            if sizes != (raw_path.stat().st_size, log_path.stat().st_size):
                                continue
                            require(status == 0 and consumed == expected and len(times) == expected and
                                    sizes[0] == expected * GRID, "incomplete or failed session")
                            return dict(seconds=time.monotonic() - begin, samples=consumed, interrupted=False)
                        require(time.monotonic() - last_activity < 20 and time.monotonic() - begin < 120,
                                "decoder watchdog timeout")
                        time.sleep(0.005)
            finally:
                if proc.poll() is None:
                    proc.kill()
                proc.wait(timeout=10)


def checkpoint_session(source, root, key, source_hash, hz, timebase, interrupt=False):
    """Restore a verified contiguous prefix, then use one continuous session."""
    begin = time.monotonic()
    restored, prior_tail, start = hashlib.sha256(), [], 0
    stored_bytes = 0
    for start in range(0, DURATION, WINDOW):
        try:
            samples = read_record(root, key, start, start + WINDOW, hz, timebase)
        except (FileNotFoundError, ValueError):
            # Never reuse records after a broken prefix; recompute the suffix.
            break
        for sample in samples:
            restored.update(sample)
        prior_tail = samples[-hz:]
        stored_bytes += record_path(root, start).stat().st_size
    else:
        start = DURATION
    hashes, hash_seconds = 0, 0.0

    def verify():
        nonlocal hashes, hash_seconds
        started = time.monotonic()
        require(digest_file(source) == source_hash, "source changed during checkpoint session")
        hash_seconds += time.monotonic() - started
        hashes += 1

    verify()
    reused = start // WINDOW
    if start == DURATION:
        return dict(digest=restored.hexdigest(), reused_windows=reused, new_windows=0,
                    sessions=0, new_samples=0, bytes_written=0, stored_bytes=stored_bytes,
                    seconds=time.monotonic() - begin, hash_seconds=hash_seconds, source_hashes=hashes,
                    interrupted=False)
    seek = max(0, start - 1)
    overlap = list(prior_tail)
    pending, next_start, new_windows, written = [], start, 0, 0

    def consume(sample):
        nonlocal next_start, new_windows, written
        if overlap:
            require(sample == overlap.pop(0), "restored overlap mismatch")
            return
        pending.append(sample)
        if len(pending) == WINDOW * hz:
            verify()
            written += write_record(root, key, next_start, next_start + WINDOW, hz, pending)
            for item in pending:
                restored.update(item)
            pending.clear()
            next_start += WINDOW
            new_windows += 1

    require(not interrupt or start == 0, "interruption control requires a fresh prefix")
    run = session(source, hz, seek, DURATION, timebase, consume,
                  stop_after=2 * WINDOW * hz if interrupt else None)
    require(not overlap and not pending, "unverified partial window")
    require(interrupt or next_start == DURATION, "incomplete assembled sequence")
    verify()
    return dict(digest=restored.hexdigest(), reused_windows=reused, new_windows=new_windows,
                sessions=1, new_samples=run["samples"], bytes_written=written,
                stored_bytes=stored_bytes + written, seconds=time.monotonic() - begin,
                hash_seconds=hash_seconds, source_hashes=hashes, interrupted=run["interrupted"])


def control(root, source, hz, timebase, source_hash, version):
    key = hashlib.sha256(b"continuous-checkpoint-lab-v1" + source_hash + version
                         + struct.pack("<III", hz, WINDOW, timebase)).digest()
    reference = hashlib.sha256()
    ordinary = session(source, hz, 0, DURATION, timebase, reference.update, ordinary=True)
    segmented = hashlib.sha256()
    begin = time.monotonic()
    for start in range(0, DURATION, WINDOW):
        session(source, hz, start, start + WINDOW, timebase, segmented.update)
    segmented_seconds = time.monotonic() - begin
    require(segmented.digest() == reference.digest(), "segmented reference differs")
    fresh_root, interrupted_root = root / "fresh", root / "interrupted"
    fresh_root.mkdir(parents=True)
    interrupted_root.mkdir()
    fresh = checkpoint_session(source, fresh_root, key, source_hash, hz, timebase)
    require(fresh["digest"] == reference.hexdigest() and fresh["new_windows"] == 4, "fresh parity failure")
    stopped = checkpoint_session(source, interrupted_root, key, source_hash, hz, timebase, True)
    require(stopped["interrupted"] and stopped["new_windows"] == 2, "interruption did not retain two windows")
    resumed = checkpoint_session(source, interrupted_root, key, source_hash, hz, timebase)
    require(resumed["digest"] == reference.hexdigest() and resumed["reused_windows"] == 2 and
            resumed["new_windows"] == 2 and resumed["new_samples"] == (12 + 1) * hz, "resume parity failure")
    warm = checkpoint_session(source, interrupted_root, key, source_hash, hz, timebase)
    require(warm["digest"] == reference.hexdigest() and warm["sessions"] == 0, "warm parity failure")
    damaged = record_path(interrupted_root, WINDOW)
    with damaged.open("r+b") as file:
        file.seek(HEADER.size + SAMPLE.size)
        byte = file.read(1)
        file.seek(-1, os.SEEK_CUR)
        file.write(bytes([byte[0] ^ 1]))
    repaired = checkpoint_session(source, interrupted_root, key, source_hash, hz, timebase)
    require(repaired["digest"] == reference.hexdigest() and repaired["reused_windows"] == 1 and
            repaired["new_windows"] == 3, "corruption recovery failure")
    return dict(hz=hz, ordinary_seconds=ordinary["seconds"], segmented_seconds=segmented_seconds,
                fresh=fresh, interrupted=stopped, resumed=resumed, warm=warm, repaired=repaired)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--repeat", type=int, choices=range(1, 4), default=1)
    args = parser.parse_args(argv)
    args.output_dir.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="continuous-", dir=args.output_dir))
    version = subprocess.check_output(["ffmpeg", "-version"], timeout=10)
    rows = []
    for gop in (48, 192):
        source = root / f"gop-{gop}.mp4"
        subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-n", "-f", "lavfi", "-i",
                        f"testsrc2=s=640x360:r={RATE}:d={DURATION}", "-c:v", "libx264", "-threads", "2",
                        "-g", str(gop), "-bf", "3", "-sc_threshold", "0", "-pix_fmt", "yuv420p",
                        str(source)], check=True, timeout=120)
        timebase = int(subprocess.check_output(["ffprobe", "-v", "error", "-select_streams", "v:0",
                                              "-show_entries", "stream=time_base", "-of", "csv=p=0",
                                              str(source)], timeout=10).decode().strip().split("/")[1])
        require(timebase % RATE == 0, "unsupported generated timebase")
        source_hash = digest_file(source)
        for hz in (4, 8):
            for trial in range(args.repeat):
                row = control(root / f"gop-{gop}-hz-{hz}-trial-{trial}", source, hz,
                              timebase, source_hash, version)
                rows.append(dict(gop=gop, trial=trial + 1, **row))
                print(json.dumps(rows[-1]), flush=True)
    result = dict(valid=True, ffmpeg=version.decode().splitlines()[0], rows=rows,
                  notes="Generated CFR only. Paced interruption timings are not performance comparisons. "
                        "Temporary full session spools, raw checkpoint storage, no product speedup claim.")
    (root / "summary.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
