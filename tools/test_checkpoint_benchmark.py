"""Checkpoint measurement contract without running media subprocesses."""
import tempfile
from pathlib import Path
import unittest

from checkpoint_benchmark import payloads, validate_checkpoint


class CheckpointBenchmarkTests(unittest.TestCase):
    def test_batch_and_storage_counters(self):
        row = dict(hits=0, decodes=8, writes=8, bytes_written=100, unpacked_bytes=200,
                   verification_batches=2, source_hashes=5, source_bytes_hashed=500)
        self.assertEqual(validate_checkpoint(row, 4, "cold"), [])
        self.assertTrue(validate_checkpoint(row, 1, "cold"))
        self.assertTrue(validate_checkpoint({**row, "verification_batches": 1}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "bytes_written": 201}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "writes": 7}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "hits": 1}, 4, "cold"))
        self.assertTrue(validate_checkpoint(row, 4, "warm"))
        warm = {k: 0 for k in row}
        self.assertEqual(validate_checkpoint(warm, 4, "warm"), [])
        self.assertTrue(validate_checkpoint({**warm, "decodes": True}, 4, "warm"))

    def test_exact_payload_digest_ignores_only_key_and_checksum(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            path = root / "a.ucfp"
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"payload" + bytes(32))
            first = payloads(root)
            path.write_bytes(b"UNCPFP01" + b"x" * 32 + b"payload" + b"y" * 32)
            self.assertEqual(first, payloads(root))
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"changed" + bytes(32))
            self.assertNotEqual(first, payloads(root))
            path.write_bytes(b"UNCPFP01")
            with self.assertRaises(ValueError):
                payloads(root)
