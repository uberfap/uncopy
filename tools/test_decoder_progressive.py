"""Unit controls for research-only progressive proposal and coverage accounting."""
import unittest

from decoder_progressive import (FEATURE_BYTES, GRID, describe, error, exact_range,
                                 feature, grid_identity, largest_gap, orientations,
                                 propose, rotate, verify)


class ProgressiveTests(unittest.TestCase):
    def test_feature_reduction_and_rotation(self):
        grid = bytes([10, 20, 30]) * (GRID // 3)
        self.assertEqual(feature(grid), bytes([10, 20, 30]) * 64)
        value = bytes(range(FEATURE_BYTES))
        choices = orientations(value)
        self.assertEqual(len(set(choices)), 4)
        self.assertEqual(rotate(choices[-1]), value)
        self.assertEqual(error(value, value), 0)

    def test_sparse_proposal_localizes_rotated_query(self):
        # Widely separated constant colors plus a distinctive orientation.
        frames = [bytes([v]) * FEATURE_BYTES for v in (0, 60, 120, 180, 240)]
        frames[2] = bytes(range(FEATURE_BYTES))
        source = list(enumerate(frames))
        query = [(0, rotate(frames[2])), (1, frames[3])]
        candidates = propose(source[2:4], query, len(source))
        self.assertEqual(candidates[0]["offset"], 2)
        self.assertEqual(candidates[0]["votes"], 2)
        self.assertTrue(verify(source, query, candidates[0]))
        self.assertFalse(verify(source, query, {"offset": 0, "rotation": 0}))
        self.assertEqual(propose([], query, len(source)), [])

    def test_absence_of_anchors_cannot_establish_negative(self):
        value = bytes([100]) * FEATURE_BYTES
        query = [(0, value), (1, value)]
        source = [(0, bytes(FEATURE_BYTES)), (6, bytes([255]) * FEATURE_BYTES)]
        self.assertEqual(propose(source, query, 8), [])
        self.assertEqual(largest_gap(source, 8), 5)
        self.assertEqual(largest_gap([], 8), 8)
        # Identical samples are present between the sparse anchors.
        self.assertTrue(verify([(3, value), (4, value)], query,
                               {"offset": 3, "rotation": 0}))

    def test_coverage_is_not_timestamp_or_grid_parity(self):
        grid = bytes(GRID)
        good = [(0, (0.0, grid)), (1, (0.125, grid))]
        shifted = [(0, (0.0, grid)), (1, (1 / 6, grid))]
        self.assertTrue(exact_range(good, 0, 2))
        self.assertFalse(exact_range(shifted, 0, 2))
        self.assertNotEqual(grid_identity(good[1][1]), grid_identity(shifted[1][1]))
        self.assertEqual(describe(good), describe(shifted))

    def test_candidate_budget_and_bounds(self):
        value = bytes([100]) * FEATURE_BYTES
        source = [(i, value) for i in range(20)]
        query = [(i, value) for i in range(4)]
        candidates = propose(source, query, 20)
        self.assertEqual(len(candidates), 4)
        self.assertTrue(all(0 <= c["offset"] <= 16 for c in candidates))
        self.assertTrue(all(c["votes"] == 4 for c in candidates))
        self.assertEqual(propose(source, query, 20, limit=1), candidates[:1])


if __name__ == "__main__":
    unittest.main()
