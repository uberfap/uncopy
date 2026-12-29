"""Exercise real checkpoint recovery with disposable caches on Linux or Windows.

Generated controls or explicitly selected local MP4 files; never modify media or
an existing cache. Requires FFmpeg/ffprobe and psutil (process-tree observations
and Windows process-tree termination). Timings and RSS are observational only.
"""
import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import platform
import signal
import struct
import subprocess
import sys
import tempfile
import time

from checkpoint_benchmark import eligible_metadata, media_tool_hashes, nonnegative, PROBE_FIELDS, save_json
from decoder_benchmark import fingerprint, payloads, tool_version
from decoder_fixtures import encode
from decoder_telemetry import HostSamples, host_observations
from evidence import compare, read_json, report_schema


@dataclass(frozen=True)
class Record:
    path: Path
    start: int
    end: int
    hz: int
    samples: int
    total_samples: int
    size: int


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def generated(root):
    root.mkdir()
    # Fractional CFR and B frames, one short GOP and one long GOP. The
    # changing test pattern also makes an accidental raw-grid shift visible.
    source = encode(root / "full.mp4", "-f", "lavfi", "-i", "testsrc2=s=960x540:r=30000/1001:d=65.3",
                    "-c:v", "libx264", "-preset", "veryfast", "-threads", 2,
                    "-g", 48, "-bf", 3, "-sc_threshold", 0, "-pix_fmt", "yuv420p")
    padded = encode(root / "padded.mp4", "-i", source, "-vf", "pad=960:720:0:90:black",
                    "-c:v", "libx264", "-preset", "veryfast", "-threads", 2,
                    "-g", 192, "-bf", 3, "-sc_threshold", 0, "-pix_fmt", "yuv420p")
    return [(source, False), (padded, True)]


def prefilter(path, seconds):
    probe = subprocess.run(["ffprobe", "-v", "error", "-protocol_whitelist", "file",
                            "-select_streams", "V:0", "-show_entries", PROBE_FIELDS,
                            "-of", "json", str(path)], capture_output=True, text=True,
                           check=True, timeout=15)
    # Five windows are needed to create two disjoint interior gaps with
    # verified left, middle and right neighbors. Header admission is not
    # proof; real decoded PTS and overlap remain authoritative.
    require(not probe.stderr and eligible_metadata(json.loads(probe.stdout),
                                                    4 * seconds + 1, 1800, seconds),
            "input does not meet the conservative CFR/duration gate")


def record_paths(cache):
    return sorted((cache / "raw-checkpoints-v2").glob("*/*.ucrg"))


def completed_paths(cache):
    return sorted(cache.glob("*.ucfp"))


def read_record(path):
    require(path.is_file() and not path.is_symlink(), "checkpoint record is not a regular file")
    with path.open("rb") as file:
        header = file.read(76)
    require(len(header) == 76, "truncated record header")
    magic, key, start, end, hz, frames, ticks, base = struct.unpack("<8s32sIIIQQQ", header)
    require(magic in (b"UNCPRG02", b"UNCPRG03") and key.hex() == path.parent.name
            and path.name == f"{start:05}-{end:05}.ucrg" and hz == 8
            and 0 <= start < end and 0 < frames and 0 < ticks <= base // hz,
            "unexpected checkpoint identity or timeline")
    total = (frames - 1) * ticks * hz // base + 1
    count = min(end * hz, total) - max(start - 1, 0) * hz
    size = path.stat().st_size
    require(count > 0 and 108 + count * 8 < size <= 108 + count * (8 + 12288),
            "checkpoint record length outside its window bound")
    return Record(path, start, end, hz, count, total, size)


def plan_records(cache, expected_count, seconds):
    records = [read_record(path) for path in record_paths(cache)]
    require(len(records) == expected_count >= 5 and len({r.path.parent for r in records}) == 1,
            "incomplete or unexpected retained record set")
    require(all(r.start == i * seconds and r.total_samples == records[0].total_samples
                and (r.end == (i + 1) * seconds if i + 1 < len(records)
                     else r.start < r.end <= (i + 1) * seconds)
                for i, r in enumerate(records))
            and sum(r.samples - (r.hz if r.start else 0) for r in records) == records[0].total_samples,
            "retained windows are not a complete ordered timeline")
    return records


def scan_command(exe, path, cache, report, seconds, batch, threads):
    args = [str(exe), "find-excerpts", "--sampling", "dense", "--jobs", "1",
            "--hwaccel", "software", "--decoder-threads", str(threads), "--no-progress",
            "--summary", "--cache-dir", str(cache), "--json-report", str(report)]
    if batch is not None:
        args += ["--checkpoint-seconds", str(seconds), "--checkpoint-batch-windows",
                 str(batch), "--checkpoint-continuous"]
    return args + [str(path)]


def stop_tree(child, psutil):
    """Terminate only the process group/tree launched by this run."""
    if os.name == "posix":
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        child.wait(timeout=10)
        # A naturally failed scanner is not an observed interruption.
        return child.returncode == -signal.SIGKILL
    # Windows has no POSIX process groups with SIGKILL semantics. Suspend
    # the scanner before enumerating descendants so it cannot launch more.
    # psutil tracks process creation time to prevent killing a recycled PID.
    require(child.poll() is None, "scanner exited before interruption")
    root = psutil.Process(child.pid)
    descendants = []
    killed = False
    try:
        root.suspend()
        descendants = root.children(recursive=True)
        for process in reversed(descendants):
            try:
                process.kill()
            except psutil.NoSuchProcess:
                pass
    finally:
        try:
            root.kill()
            killed = True
        except psutil.NoSuchProcess:
            pass
        child.wait(timeout=10)
    _, survivors = psutil.wait_procs(descendants, timeout=10)
    require(not survivors, "decoder descendant did not terminate")
    return killed and child.returncode != 0


def launch(command, log, timeout, psutil, interrupt=None):
    start = time.monotonic()
    observations = HostSamples()
    stopped = False
    last_sample = -1.0
    with log.open("xb") as output:
        child = subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT,
                                 start_new_session=os.name == "posix")
        try:
            root = psutil.Process(child.pid)
            while child.poll() is None:
                elapsed = time.monotonic() - start
                if elapsed >= timeout:
                    raise ValueError("scan exceeded timeout")
                if elapsed - last_sample >= 0.05:
                    samples, incomplete = host_observations(root, psutil)
                    observations.add(samples, incomplete)
                    last_sample = elapsed
                if interrupt is not None and interrupt():
                    stopped = stop_tree(child, psutil)
                    break
                time.sleep(0.005 if interrupt is not None else 0.025)
            code = child.wait(timeout=10)
        except BaseException:
            if child.poll() is None:
                stop_tree(child, psutil)
            raise
    return dict(exit_code=code, wall_seconds=time.monotonic() - start,
                resources=observations.summary(), interrupted=stopped)


def validate_complete(report, expected_threads, seconds, batch):
    decoder, metrics = report["decoder"], report["metrics"]
    require(not report["issues"] and not report["partial_videos"]
            and len(report["videos"]) == metrics["discovered_files"] == 1
            and decoder.get("hardware_requested") == "software" and not decoder.get("software_fallbacks")
            and decoder.get("decoder_threads") == expected_threads
            and report["sampling_hz"] == 8,
            "incomplete or unexpected scan evidence")
    for key in ("grid_spool_bytes", "decoder_processes", "decoded_samples", "fingerprint_samples"):
        require(nonnegative(metrics.get(key)), f"invalid {key}")
    require(metrics["fingerprint_samples"] > 0, "empty fingerprint evidence")
    if batch is None:
        require("checkpoint" not in report and "checkpoint_seconds" not in decoder,
                "ordinary baseline used checkpoint mode")
    else:
        require(decoder.get("checkpoint_seconds") == seconds
                and decoder.get("checkpoint_batch_windows") == batch
                and decoder.get("checkpoint_continuous") is True
                and not decoder.get("checkpoint_sequential"), "unexpected checkpoint profile")
        require(metrics["grid_spool_bytes"] == 0, "continuous replay wrote a raw grid spool")
        fields = ("hits", "decodes", "writes", "bytes_written", "unpacked_bytes", "replay_bytes",
                  "verification_batches", "source_hashes", "source_bytes_hashed")
        require(all(nonnegative(report["checkpoint"].get(k)) for k in fields), "invalid checkpoint counters")
    return metrics


def validate_checkpoint(report, expected_hits, expected_decodes, expected_sessions,
                        expected_samples, expected_replay, source_size, batch,
                        expected_records=None):
    cp, metrics = report["checkpoint"], report["metrics"]
    require((cp["hits"], cp["decodes"], cp["writes"], metrics["decoder_processes"], metrics["decoded_samples"])
            == (expected_hits, expected_decodes, expected_decodes, expected_sessions, expected_samples),
            "checkpoint work differs from the planned restored windows and contiguous gaps")
    require(cp["replay_bytes"] == expected_replay, "unexpected logical border replay bytes")
    require(cp["source_hashes"] >= 1 and cp["source_bytes_hashed"] == cp["source_hashes"] * source_size,
            "incomplete full source hash accounting")
    if expected_decodes:
        require(0 < cp["bytes_written"] <= cp["unpacked_bytes"]
                and (expected_decodes + batch - 1) // batch <= cp["verification_batches"] <= expected_decodes
                and cp["source_hashes"] >= cp["verification_batches"] + 2,
                "incomplete checkpoint writes or verification batches")
    else:
        require(not any(cp[k] for k in ("bytes_written", "unpacked_bytes", "verification_batches")),
                "unexpected checkpoint writes without decoded windows")
    if expected_records is not None:
        require(cp["bytes_written"] == sum(r.size for r in expected_records)
                and cp["unpacked_bytes"] == sum(108 + r.samples * (12288 + 8) for r in expected_records),
                "logical checkpoint writes differ from the repaired record sizes")


def parity(reference, report, expected_payload, cache, checkpoint_digest=None):
    changes = compare(reference, report)
    require(changes["evidence_equal"] and not changes["diagnostic_changes"]
            and not changes["invariant_counter_changes"], "changed evidence or invariant counters")
    require(len(completed_paths(cache)) == 1 and payloads(cache) == expected_payload,
            "fingerprint payload differs from ordinary baseline")
    if checkpoint_digest is not None:
        require(fingerprint(completed_paths(cache)[0]) == checkpoint_digest,
                "complete checkpoint fingerprint differs from the cold profile")
    require(not record_paths(cache), "completed fingerprint did not clean up raw records")


def clone_records(records, cache):
    # Only independently enumerated files in this private generated cache;
    # no external manifest names, no original-media writes, no symlinks.
    import shutil
    for record in records:
        target = cache / "raw-checkpoints-v2" / record.path.parent.name / record.path.name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(record.path, target)
        require(fingerprint(record.path) == fingerprint(target), "checkpoint copy changed")


def exercise(exe, source, root, expected_border, seconds, batch, threads, timeout, psutil, tools_identity):
    root.mkdir()
    result = dict(valid=False, status="running", rows=[])

    def save():
        save_json(root / "summary.json", result)

    def verify_identity():
        require(identity == (fingerprint(source), fingerprint(exe)) and media_tool_hashes() == tools_identity,
                "source, scanner or FFmpeg tools changed")

    def scan(label, cache, checkpoint=True, interrupt=None):
        verify_identity()
        cache.mkdir(exist_ok=True)
        report_path = root / (label + ".json")
        row = dict(pass_name=label)
        row.update(launch(scan_command(exe, source, cache, report_path, seconds,
                                       batch if checkpoint else None, threads),
                          root / (label + ".log"), timeout, psutil, interrupt))
        result["rows"].append(row)
        save()
        verify_identity()
        if interrupt is not None:
            require(row["interrupted"] and row["exit_code"] != 0 and not report_path.exists(),
                    "did not observe a real mid-scan interruption; try a longer input/smaller window")
            return None
        require(row["exit_code"] == 0 and report_path.is_file(), "scan failed or report missing")
        report = report_schema(read_json(report_path))
        metrics = validate_complete(report, threads, seconds, batch if checkpoint else None)
        row.update(checkpoint=report.get("checkpoint"), decoded_samples=metrics["decoded_samples"],
                   decoder_processes=metrics["decoder_processes"], grid_spool_bytes=metrics["grid_spool_bytes"],
                   fingerprint_samples=metrics["fingerprint_samples"])
        save()
        return report

    save()
    try:
        prefilter(source, seconds)
        identity = (fingerprint(source), fingerprint(exe))
        source_size = source.stat().st_size
        ordinary = root / "ordinary-cache"
        reference = scan("ordinary", ordinary, checkpoint=False)
        require(len(completed_paths(ordinary)) == 1 and reference["metrics"]["decoder_processes"] == 1,
                "ordinary source was not decoded into exactly one fingerprint")
        baseline_payload = payloads(ordinary)
        cold = root / "cold-cache"
        fresh = scan("cold", cold)
        parity(reference, fresh, baseline_payload, cold)
        checkpoint_digest = fingerprint(completed_paths(cold)[0])
        cp = fresh["checkpoint"]
        count, total = cp["decodes"], fresh["metrics"]["decoded_samples"]
        require(count >= 5 and total > 0, "not enough decoded windows for fragmented repair")
        bordered = cp["replay_bytes"] > 0
        if expected_border is not None:
            require(bordered is expected_border, "generated border control was not exercised")
        replay = cp["bytes_written"] if bordered else 0
        validate_checkpoint(fresh, 0, count, 1, total, replay, source_size, batch)
        result.update(window_count=count, border_replay=bordered)

        # Reproduce the documented failure-to-publish experiment, rather than
        # reverse-engineering the profile key. Block ONLY the final fingerprint
        # name in an otherwise empty cache; raw writes are unaffected.
        retained = root / "retained-cache"
        retained.mkdir()
        barrier = retained / completed_paths(cold)[0].name
        barrier.mkdir()
        seeded = scan("retain-on-publication-failure", retained)
        validate_checkpoint(seeded, 0, count, 1, total, replay, source_size, batch)
        changes = compare(reference, seeded)
        require(changes["evidence_equal"] and not changes["diagnostic_changes"]
                and not changes["invariant_counter_changes"] and barrier.is_dir()
                and not any(p.is_file() for p in completed_paths(retained)), "publication barrier failed")
        barrier.rmdir()
        records = plan_records(retained, count, seconds)
        require(records[0].total_samples == total, "retained records differ from the cold timeline")
        validate_checkpoint(fresh, 0, count, 1, total, replay, source_size, batch, records)
        validate_checkpoint(seeded, 0, count, 1, total, replay, source_size, batch, records)
        # Two separated gaps: one missing record and one truncated record.
        fragment = root / "fragment-cache"
        clone_records(records, fragment)
        gaps = [1, count - 2]
        cloned = record_paths(fragment)
        cloned[gaps[0]].unlink()
        cloned[gaps[1]].write_bytes(b"intentional checkpoint truncation")
        repaired = scan("fragmented-repair", fragment)
        validate_checkpoint(repaired, count - 2, 2, 2, sum(records[i].samples for i in gaps),
                            replay, source_size, batch, [records[i] for i in gaps])
        parity(reference, repaired, baseline_payload, fragment, checkpoint_digest)
        verify_identity()
        warm = scan("fragmented-warm", fragment)
        validate_checkpoint(warm, 0, 0, 0, 0, 0, source_size, batch)
        parity(reference, warm, baseline_payload, fragment, checkpoint_digest)

        # Terminate during genuine decode, not during fixture generation, and
        # require a verified proper prefix to remain. A lost timing race must
        # be a failed gate, not a purported successful interruption.
        interrupted = root / "interrupt-cache"
        scan("interrupted", interrupted, interrupt=lambda: bool(record_paths(interrupted)))
        prefix = record_paths(interrupted)
        require(0 < len(prefix) < count and not completed_paths(interrupted),
                "interruption did not leave a proper prefix and no completed fingerprint")
        require(all(path.name == record.path.name and path.parent.name == record.path.parent.name
                    and fingerprint(path) == fingerprint(record.path)
                    for path, record in zip(prefix, records)), "interrupted records differ from verified prefix")
        restored = scan("interrupted-resume", interrupted)
        length = len(prefix)
        expected_work = total - records[length].start * records[length].hz + records[length].hz
        validate_checkpoint(restored, length, count - length, 1, expected_work, replay, source_size, batch,
                            records[length:])
        parity(reference, restored, baseline_payload, interrupted, checkpoint_digest)
        warm = scan("interrupted-warm", interrupted)
        validate_checkpoint(warm, 0, 0, 0, 0, 0, source_size, batch)
        parity(reference, warm, baseline_payload, interrupted, checkpoint_digest)
        result.update(valid=True, status="complete", interrupted_prefix_windows=length,
                      exact_payload_parity=True, complete_checkpoint_parity=True)
    except KeyboardInterrupt:
        result["status"] = "interrupted"
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, psutil.Error) as error:
        result.update(status="failed", error=str(error))
    save()
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--generated", action="store_true")
    parser.add_argument("--seconds", type=int, choices=range(5, 121))
    parser.add_argument("--batch", type=int, choices=range(1, 9), default=1)
    parser.add_argument("--threads", type=int, choices=range(1, 9), default=1)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args(argv)
    if args.generated == bool(args.files) or args.timeout < 1:
        parser.error("choose generated fixtures or explicit files and a positive timeout")
    seconds = args.seconds or (5 if args.generated else 30)
    if args.generated and seconds > 15:
        parser.error("generated controls need at least five windows")
    try:
        import psutil
    except ImportError:
        parser.exit(2, "Install psutil to measure process RSS and safely terminate the decoder tree.\n")
    try:
        exe = args.uncopy.resolve(strict=True)
        files = [p.resolve(strict=True) for p in args.files]
        require(exe.is_file() and all(p.is_file() for p in files) and len(files) == len(set(files)),
                "use a regular scanner executable and distinct regular input files")
        versions = {name: tool_version(name) for name in ("ffmpeg", "ffprobe")}
        hashes = media_tool_hashes()
        require(all(versions.values()) and all(hashes.values()), "FFmpeg and ffprobe must be available")
        args.output_dir.mkdir(parents=True, exist_ok=True)
        root = Path(tempfile.mkdtemp(prefix="recovery-", dir=args.output_dir.resolve()))
        cases = generated(root / "generated") if args.generated else [(path, None) for path in files]
        version = subprocess.run([str(exe), "--version"], capture_output=True, text=True,
                                 check=True, timeout=10).stdout.strip()
        require(bool(version), "missing scanner version")
        result = dict(valid=False, status="running", schema_version=1,
                      kind="checkpoint-recovery-gate", platform=platform.platform(), **versions,
                      scanner_version=version, scanner_sha256=fingerprint(exe), tool_sha256=hashes,
                      generated=args.generated, seconds=seconds, batch=args.batch, threads=args.threads, cases=[],
                      note="Logical checkpoint I/O; sampled host counters are not physical disk or peak-RSS guarantees.")
        save_json(root / "summary.json", result)
        for index, (source, expected_border) in enumerate(cases, 1):
            print(f"Checkpoint recovery case {index}/{len(cases)}", file=sys.stderr, flush=True)
            case = exercise(exe, source, root / f"case-{index}", expected_border, seconds,
                            args.batch, args.threads, args.timeout, psutil, hashes)
            result["cases"].append(case)
            if not case["valid"]:
                result["status"] = case["status"]
                break
            save_json(root / "summary.json", result)
        if len(result["cases"]) == len(cases) and all(case["valid"] for case in result["cases"]):
            result.update(valid=True, status="complete")
        save_json(root / "summary.json", result)
        print(f"{root / 'summary.json'}: {result['status']}")
        return 0 if result["valid"] else (130 if result["status"] == "interrupted" else 1)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(2, f"Recovery gate refused: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
