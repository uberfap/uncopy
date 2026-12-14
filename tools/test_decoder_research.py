"""Small controls for the generated packet and window lab."""
import unittest

from decoder_research import anchors, plan, propose, subset


class PacketLab(unittest.TestCase):
    def test_find_shift_in_decode_order_with_reordered_presentation(self):
        def packets(offset):
            return [dict(data_hash=str(n), pts_time=str(offset + t / 24))
                    for n, t in enumerate([0, 3, 1, 2, 6, 4, 5, 8, 7])]
        result = propose(anchors(packets(8)), anchors(packets(0)))
        self.assertEqual(result, dict(source_minus_query=8, votes=6))
        self.assertIsNone(propose(anchors(packets(8)), anchors(packets(0)[:5])))

    def test_suppress_repeated_and_conflicting_anchors(self):
        repeated = [dict(data_hash="A", pts_time="0")] * 200
        self.assertEqual(anchors(repeated), {})
        self.assertIsNone(propose({i: i for i in range(8)},
                                  {i: i + (i % 2) for i in range(8)}))

    def test_merge_shared_decode_dependencies_and_remove_gaps(self):
        windows = [(10, 12), (2, 4), (5, 6), (11, 13)]
        self.assertEqual(plan(windows, [0, 4, 8]), [[2, 6], [10, 13]])
        self.assertEqual(subset([(t, t) for t in range(14)], windows),
                         [(t, t) for t in (2, 3, 5, 10, 11, 12)])


class SparseLab(unittest.TestCase):
    def test_right_angle_offset_and_rejection_of_flat_anchors(self):
        from decoder_native import orientations, retrieve
        grid = bytes((n * n + 21 * n) % 256 for n in range(64))
        variants = list(orientations(grid))
        self.assertEqual(len(set(variants)), 8)
        for query in variants:
            self.assertEqual(retrieve([(16, grid)], [(4.625, query)]), [(11.375, 1)])
        black = bytes(64)
        self.assertEqual(retrieve([(16, black)], [(4.625, black)]), [])
