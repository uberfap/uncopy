"""Small independent record-format controls."""
import hashlib
from pathlib import Path
import tempfile
import unittest

from continuous_checkpoints import GRID, SAMPLE, read_record, write_record, record_path


class ContinuousCheckpointTests(unittest.TestCase):
    def test_roundtrip_identity_and_corruption(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            key = hashlib.sha256(b"source and decoder").digest()
            samples = [SAMPLE.pack(i * 3, i / 8) + bytes([i]) * GRID for i in range(8)]
            size = write_record(root, key, 0, 1, 8, samples)
            path = record_path(root, 0)
            self.assertEqual(size, path.stat().st_size)
            self.assertEqual(samples, read_record(root, key, 0, 1, 8, 24))
            with self.assertRaises(ValueError):
                read_record(root, bytes(32), 0, 1, 8, 24)
            original = path.read_bytes()
            path.write_bytes(original + b"x")
            with self.assertRaises(ValueError):
                read_record(root, key, 0, 1, 8, 24)
            damaged = bytearray(original)
            damaged[100] ^= 1
            path.write_bytes(damaged)
            with self.assertRaises(ValueError):
                read_record(root, key, 0, 1, 8, 24)

    def test_incomplete_and_displaced_samples(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            key = bytes(32)
            sample = SAMPLE.pack(9, 0.0) + bytes(GRID)
            with self.assertRaises(ValueError):
                write_record(root, key, 0, 1, 4, [sample])
            write_record(root, key, 0, 1, 4, [sample] * 4)
            with self.assertRaises(ValueError):
                read_record(root, key, 0, 1, 4, 24)
