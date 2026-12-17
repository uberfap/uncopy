"""Offline diagnostics of existing RGB16 cache payloads."""
import hashlib
from pathlib import Path
import struct
import tempfile
import unittest

from decoder_payload_diagnostics import read_entry, compare_variants, FRAME_BYTES


class PayloadDiagnostics(unittest.TestCase):
    def test_shifted_exact_frames_are_not_rgb_conversion_errors(self):
        def frame(value):
            return bytes([value]) * FRAME_BYTES
        region = (0, 0, 64, 64)
        left = [(region, {0.: frame(1), .125: frame(2), .25: frame(3),
                          .375: frame(3)})]
        right = [(region, {0.: frame(1), .14: frame(2), .265: frame(3),
                           .39: frame(3), .515: frame(4)})]
        row, = compare_variants(left, right)
        self.assertEqual(row["missing_timestamps"], 3)
        sequence = row["sequence"]
        aligned = next(s for s in sequence["index_alignment"]
                       if s["candidate_index_minus_reference"] == 0)
        self.assertEqual(aligned["exact_rgb"], 4)
        unique = sequence["unique_exact_rgb_timestamp_delta_seconds"]
        self.assertEqual(unique["count"], 2)
        self.assertAlmostEqual(unique["maximum"], .015)

    def test_exact_timestamp_and_pixel_drift(self):
        def entry(root, name, frames):
            payload = struct.pack("<IdB4BQ", 8, 2.0, 1, 0, 0, 64, 64, len(frames))
            payload += b"".join(struct.pack("<d", t) + bytes([v]) * FRAME_BYTES
                                for t, v in frames)
            path = root / name
            path.write_bytes(b"UNCPFP01" + bytes(32) + payload + bytes(32))
            key, digest, variants = read_entry(path)
            self.assertEqual(key, (8, 2.0))
            self.assertEqual(digest, hashlib.sha256(payload).hexdigest())
            return variants
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            reference = entry(root, "ref", [(0., 4), (.125, 5), (.25, 6)])
            candidate = entry(root, "gpu", [(0., 4), (.125, 8), (.375, 6)])
            row, = compare_variants(reference, candidate)
            self.assertEqual(row["missing_timestamps"], 1)
            self.assertEqual(row["extra_timestamps"], 1)
            self.assertEqual(row["changed_common_frames"], 1)
            self.assertEqual(row["first_changed_time"], .125)
            self.assertEqual(row["maximum_channel_difference"], 3)
            self.assertEqual(row["mean_absolute_difference_on_common_frames"], 1.5)
            path = root / "gpu"
            path.write_bytes(path.read_bytes()[:-1])
            with self.assertRaises(ValueError):
                read_entry(path)


if __name__ == "__main__":
    unittest.main()
