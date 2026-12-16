"""Check PTS alignment and first-in-bucket comparison without FFmpeg."""
from fractions import Fraction
from pathlib import Path
import tempfile
import unittest

from decoder_grid_diagnostics import compare, read_stream, GRID_BYTES


class GridDiagnostics(unittest.TestCase):
    def test_graph_reset_extra_sample_is_removable(self):
        a, b, c = (bytes([v]) * GRID_BYTES for v in (1, 2, 3))
        left = [(Fraction(0), a), (Fraction(2, 15), b)]
        right = left + [(Fraction(1, 6), c)]
        result = compare(left, right, 8)
        self.assertEqual(result["extra_candidate_timestamps"], 1)
        self.assertEqual(result["missing_reference_timestamps"], 0)
        self.assertTrue(result["first_per_bucket_exact_pts_and_rgb"])
        changed = [(Fraction(0), a), (Fraction(2, 15), c)]
        self.assertEqual(compare(left, changed, 8)["common_timestamps_without_exact_rgb"], 1)
        self.assertFalse(compare(left, changed, 8)["first_per_bucket_exact_pts_and_rgb"])

    def test_utf16_log_and_graph_reset(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            raw = root / "raw"
            log = root / "log"
            raw.write_bytes(bytes(2 * GRID_BYTES))
            log.write_text("[showinfo] config in time_base: 1/15360\n"
                           "[showinfo] n: 0 pts: 0 pts_time:0\n"
                           "[showinfo] config in time_base: 1/15360\n"
                           "[showinfo] n: 0 pts: 2048 pts_time:0.133333\n",
                           encoding="utf-16")
            records, resets = read_stream(raw, log)
            self.assertEqual([t for t, _ in records], [Fraction(0), Fraction(2, 15)])
            self.assertEqual(resets, [float(Fraction(2, 15))])
            raw.write_bytes(bytes(GRID_BYTES))
            with self.assertRaises(ValueError):
                read_stream(raw, log)


if __name__ == "__main__":
    unittest.main()
