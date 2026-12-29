"""Fail-closed tests of the recovery gate's record, I/O and evidence contracts."""
from copy import deepcopy
from pathlib import Path
import struct
import sys
import tempfile
import unittest

from checkpoint_recovery_gate import (Record, launch, parity, plan_records, read_record,
                                      scan_command, validate_checkpoint, validate_complete)
from test_checkpoint_matrix import report as base_report
from decoder_benchmark import fingerprint, payloads


class RecoveryGateTests(unittest.TestCase):
    def records(self, root):
        parent = root / "raw-checkpoints-v2" / ("a" * 64)
        parent.mkdir(parents=True)
        for start in range(0, 25, 5):
            end = start + 5
            path = parent / f"{start:05}-{end:05}.ucrg"
            # Simulate the record shape only. The real Rust decoder, not this
            # parser, validates the BLAKE3 checksum, packing and content.
            samples = (end - max(0, start - 1)) * 8
            header = struct.pack("<8s32sIIIQQQ", b"UNCPRG03", bytes.fromhex(parent.name),
                                 start, end, 8, 24 * 25, 1, 24)
            path.write_bytes(header + bytes(samples * 8 + 33))
        return parent

    def test_fragment_plan_shape_and_lookbehind(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            parent = self.records(root)
            records = plan_records(root, 5, 5)
            self.assertEqual([r.samples for r in records], [40, 48, 48, 48, 48])
            self.assertEqual(records[0].total_samples, 200)
            (parent / "00010-00015.ucrg").unlink()
            with self.assertRaises(ValueError):
                plan_records(root, 5, 5)

    def test_record_header_length_and_identity_are_checked(self):
        with tempfile.TemporaryDirectory() as work:
            parent = self.records(Path(work))
            path = parent / "00005-00010.ucrg"
            good = path.read_bytes()
            for broken in (good[:40], b"badmagic" + good[8:],
                           good[:8] + bytes(32) + good[40:], good[:100]):
                path.write_bytes(broken)
                with self.assertRaises(ValueError):
                    read_record(path)
            path.write_bytes(good)
            path.rename(parent / "00006-00010.ucrg")
            with self.assertRaises(ValueError):
                read_record(parent / "00006-00010.ucrg")

    def report(self):
        data = base_report()
        data.update(videos=[{"path": "a"}], matches=[])
        data["decoder"] = dict(hardware_requested="software", decoder_threads=1,
                               checkpoint_seconds=5, checkpoint_batch_windows=1,
                               checkpoint_continuous=True)
        data["metrics"].update(discovered_files=1, grid_spool_bytes=0,
                               decoder_processes=2, decoded_samples=96,
                               fingerprint_samples=200)
        data["checkpoint"] = dict(hits=3, decodes=2, writes=2, bytes_written=2000,
                                  unpacked_bytes=2 * (108 + 48 * 12296),
                                  replay_bytes=5000, verification_batches=2,
                                  source_hashes=5, source_bytes_hashed=500)
        return data

    def check_repair(self, data):
        validate_complete(data, 1, 5, 1)
        expected = [Record(Path("a"), 5, 10, 8, 48, 200, 1000),
                    Record(Path("b"), 15, 20, 8, 48, 200, 1000)]
        validate_checkpoint(data, 3, 2, 2, 96, 5000, 100, 1, expected)

    def test_repair_can_read_more_replay_bytes_than_it_writes(self):
        self.check_repair(self.report())

    def test_repair_rejects_wrong_counters_and_unbounded_spool(self):
        for field in ("hits", "decodes", "writes", "bytes_written", "unpacked_bytes",
                      "replay_bytes", "verification_batches", "source_hashes", "source_bytes_hashed"):
            data = self.report()
            if field == "source_hashes":
                data["checkpoint"][field] = 0
            else:
                data["checkpoint"][field] += 1
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.check_repair(data)
        for field in ("grid_spool_bytes", "decoder_processes", "decoded_samples"):
            data = self.report()
            data["metrics"][field] += 1
            with self.subTest(field=field), self.assertRaises(ValueError):
                self.check_repair(data)

    def test_refuses_silent_profile_change_and_incomplete_evidence(self):
        for patch in (dict(checkpoint_continuous=False), dict(checkpoint_seconds=10),
                      dict(checkpoint_batch_windows=4), dict(checkpoint_sequential=["a"]),
                      dict(software_fallbacks=["a"]), dict(decoder_threads=2)):
            data = self.report()
            data["decoder"].update(patch)
            with self.assertRaises(ValueError):
                self.check_repair(data)
        for field in ("issues", "partial_videos"):
            data = self.report()
            data[field] = ["not complete"]
            with self.assertRaises(ValueError):
                self.check_repair(data)

    def test_warm_cannot_decode_or_replay(self):
        data = self.report()
        data["metrics"].update(decoder_processes=0, decoded_samples=0)
        for k in ("hits", "decodes", "writes", "bytes_written", "unpacked_bytes",
                  "replay_bytes", "verification_batches"):
            data["checkpoint"][k] = 0
        validate_checkpoint(data, 0, 0, 0, 0, 0, 100, 1)
        for key in ("replay_bytes", "writes", "hits"):
            broken = deepcopy(data)
            broken["checkpoint"][key] = 1
            with self.assertRaises(ValueError):
                validate_checkpoint(broken, 0, 0, 0, 0, 0, 100, 1)

    def test_same_profile_parity_checks_whole_fingerprint_not_only_payload(self):
        with tempfile.TemporaryDirectory() as work:
            cache = Path(work)
            path = cache / "one.ucfp"
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"payload" + bytes(32))
            same = base_report()
            expected_payload, digest = payloads(cache), fingerprint(path)
            parity(same, same, expected_payload, cache, digest)
            path.write_bytes(b"UNCPFP01" + bytes([1]) * 32 + b"payload" + bytes(32))
            self.assertEqual(payloads(cache), expected_payload)
            with self.assertRaises(ValueError):
                parity(same, same, expected_payload, cache, digest)

    def test_real_child_interruption_is_observed_not_inferred(self):
        try:
            import psutil
        except ImportError:
            self.skipTest("psutil not installed")
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            marker = root / "ready"
            args = [sys.executable, "-c", "import pathlib, sys, time; "
                    "pathlib.Path(sys.argv[1]).touch(); time.sleep(5)", str(marker)]
            row = launch(args, root / "log", 10, psutil, interrupt=marker.is_file)
            self.assertTrue(marker.is_file())
            self.assertTrue(row["interrupted"])
            self.assertNotEqual(row["exit_code"], 0)

    def test_command_is_explicit_opt_in_and_disposable_cache(self):
        args = scan_command(Path("uncopy"), Path("media.mp4"), Path("new-cache"),
                            Path("report.json"), 5, 1, 1)
        self.assertIn("--checkpoint-continuous", args)
        self.assertEqual(args[args.index("--cache-dir") + 1], "new-cache")
        self.assertNotIn("--checkpoint-auto-min-seconds", args)
        ordinary = scan_command(Path("uncopy"), Path("media.mp4"), Path("reference-cache"),
                                Path("reference.json"), 5, None, 1)
        self.assertNotIn("--checkpoint-seconds", ordinary)


if __name__ == "__main__":
    unittest.main()
